//! Argument grammars for the commands Auto-Review may run without a reviewer.
//!
//! A command is on the floor only when every word of it is recognized: the
//! program is written bare, each option is listed here with its arity, and
//! each path a write command takes stays inside the workspace. Options are
//! read the way getopt reads them, so clustered and attached forms resolve to
//! the same option as the spaced form. Long options must be spelled in full.
//! Anything unrecognized is not on the floor.

use super::{
    contains_shell_composition, is_agent_readonly_find, is_codewhale_readonly_invocation,
    lex_readonly_command, safe_command_arguments_are_read_only,
    windows_words::{exact_windows_text, expands_a_variable, names_a_network_path},
};

/// What a recognized command does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FloorCommand {
    /// Reads only.
    Read,
    /// Changes the directory that later commands in the same line run in.
    ChangeDirectory(String),
    /// Writes to these workspace-relative paths, or to the Git work tree of
    /// the current directory when the list is empty.
    WorkspaceWrite(Vec<String>),
}

#[derive(Clone, Copy)]
enum Operands {
    None,
    Any,
    AtMostOne,
    Paths,
}

struct Grammar {
    /// Short options without a value.
    switches: &'static str,
    /// Short options whose value is the rest of the word or the next word.
    values: &'static str,
    /// Short options whose optional value can only be attached.
    attached: &'static str,
    /// Long options without a value.
    long: &'static str,
    /// Long options with a required value (`--name=v` or `--name v`).
    long_values: &'static str,
    /// Long options with an optional value (`--name` or `--name=v`).
    long_optional: &'static str,
    /// Whether `-5` is a count.
    count: bool,
    operands: Operands,
}

const EMPTY: Grammar = Grammar {
    switches: "",
    values: "",
    attached: "",
    long: "",
    long_values: "",
    long_optional: "",
    count: false,
    operands: Operands::None,
};

const COPY: Grammar = Grammar {
    switches: "afinpPrRvHLudT",
    values: "t",
    long: "--archive --force --interactive --no-clobber --recursive --verbose --update \
           --dereference --no-dereference --no-target-directory --strip-trailing-slashes",
    long_values: "--target-directory",
    operands: Operands::Paths,
    ..EMPTY
};

const MOVE: Grammar = Grammar {
    switches: "finvuT",
    values: "t",
    long: "--force --interactive --no-clobber --verbose --update --no-target-directory \
           --strip-trailing-slashes",
    long_values: "--target-directory",
    operands: Operands::Paths,
    ..EMPTY
};

const MKDIR: Grammar = Grammar {
    switches: "pv",
    values: "m",
    long: "--parents --verbose",
    long_values: "--mode",
    operands: Operands::Paths,
    ..EMPTY
};

const TOUCH: Grammar = Grammar {
    switches: "acmh",
    values: "drt",
    long: "--no-create --no-dereference",
    long_values: "--date --reference --time",
    operands: Operands::Paths,
    ..EMPTY
};

const GIT_REBASE: Grammar = Grammar {
    switches: "qvn",
    long: "--continue --abort --skip --quit --quiet --verbose --stat --no-stat --autostash \
           --no-autostash --keep-base --root --no-ff --force-rebase --fork-point --no-fork-point \
           --reapply-cherry-picks --no-reapply-cherry-picks --update-refs --no-update-refs",
    long_values: "--onto",
    operands: Operands::Any,
    ..EMPTY
};

const GIT_MERGE: Grammar = Grammar {
    switches: "nqv",
    values: "m",
    long: "--ff --no-ff --ff-only --squash --no-squash --commit --no-commit --no-edit --stat \
           --no-stat --quiet --verbose --abort --quit --continue --autostash --no-autostash \
           --signoff --no-signoff",
    long_values: "--message",
    operands: Operands::Any,
    ..EMPTY
};

const GIT_CHERRY_PICK: Grammar = Grammar {
    switches: "nxs",
    values: "m",
    long: "--no-commit --signoff --ff --abort --continue --skip --quit --allow-empty \
           --allow-empty-message --keep-redundant-commits",
    long_values: "--mainline",
    operands: Operands::Any,
    ..EMPTY
};

const GIT_SWITCH: Grammar = Grammar {
    switches: "dq",
    values: "c",
    long: "--detach --quiet --no-track --guess --no-guess --progress --no-progress",
    long_values: "--create",
    operands: Operands::Any,
    ..EMPTY
};

const GIT_CHECKOUT: Grammar = Grammar {
    values: "bB",
    operands: Operands::AtMostOne,
    ..EMPTY
};

const GIT_RESET_SOFT: Grammar = Grammar {
    switches: "q",
    long: "--quiet",
    operands: Operands::AtMostOne,
    ..EMPTY
};

const GIT_STATUS: Grammar = Grammar {
    switches: "sbz",
    attached: "uM",
    long: "--short --branch --show-stash --long --ahead-behind --no-ahead-behind --renames \
           --no-renames --no-column",
    long_optional: "--porcelain --untracked-files --ignored --ignore-submodules --column \
                    --find-renames",
    operands: Operands::Any,
    ..EMPTY
};

const GIT_DIFF: Grammar = Grammar {
    switches: "pusabwRWzDt0c",
    values: "SG",
    attached: "MCUBXl",
    long: "--patch --no-patch --raw --patch-with-raw --patch-with-stat --numstat --shortstat \
           --summary --compact-summary --name-only --name-status --no-color --no-renames \
           --find-copies-harder --irreversible-delete --pickaxe-all --pickaxe-regex --text \
           --ignore-space-at-eol --ignore-space-change --ignore-all-space --ignore-blank-lines \
           --ignore-cr-at-eol --function-context --quiet --exit-code --check --full-index \
           --binary --minimal --patience --histogram --cached --staged --merge-base \
           --no-ext-diff --no-textconv --no-prefix --default-prefix --indent-heuristic \
           --no-indent-heuristic --no-relative --cumulative --cc",
    long_values: "--diff-filter --diff-algorithm --inter-hunk-context --unified \
                  --word-diff-regex --src-prefix --dst-prefix --line-prefix --stat-width \
                  --stat-name-width --stat-count",
    long_optional: "--stat --dirstat --color --color-words --color-moved --word-diff \
                    --find-renames --find-copies --break-rewrites --relative --abbrev \
                    --ignore-submodules --submodule",
    operands: Operands::Any,
    ..EMPTY
};

const GIT_LOG: Grammar = Grammar {
    switches: "pusabwRWzDtr0cmgiEFPq",
    values: "SGnL",
    attached: "MCUBXl",
    long: "--patch --no-patch --raw --patch-with-raw --patch-with-stat --numstat --shortstat \
           --summary --compact-summary --name-only --name-status --no-color --no-renames \
           --find-copies-harder --irreversible-delete --pickaxe-all --pickaxe-regex --text \
           --ignore-space-at-eol --ignore-space-change --ignore-all-space --ignore-blank-lines \
           --ignore-cr-at-eol --function-context --quiet --exit-code --check --full-index \
           --binary --minimal --patience --histogram --no-ext-diff --no-textconv --no-prefix \
           --default-prefix --indent-heuristic --no-indent-heuristic --no-relative --cc \
           --oneline --graph --all --first-parent --reverse --merges --no-merges \
           --invert-grep --all-match --regexp-ignore-case --basic-regexp --extended-regexp \
           --fixed-strings --perl-regexp --follow --relative-date --abbrev-commit \
           --no-abbrev-commit --no-abbrev --topo-order --date-order --author-date-order \
           --walk-reflogs --full-history --simplify-merges --simplify-by-decoration \
           --ancestry-path --cherry --cherry-mark --cherry-pick --left-right --left-only \
           --right-only --boundary --source --children --parents --show-pulls --dense --sparse \
           --log-size --mailmap --no-mailmap --use-mailmap --no-use-mailmap --no-decorate \
           --clear-decorations --no-notes --no-diff-merges --root --full-diff",
    long_values: "--diff-filter --diff-algorithm --inter-hunk-context --unified \
                  --word-diff-regex --src-prefix --dst-prefix --line-prefix --stat-width \
                  --stat-name-width --stat-count --max-count --skip --since --after --until \
                  --before --author --committer --grep --date --glob --exclude --min-parents \
                  --max-parents --decorate-refs --decorate-refs-exclude --encoding \
                  --diff-merges",
    long_optional: "--stat --dirstat --color --color-words --color-moved --word-diff \
                    --find-renames --find-copies --break-rewrites --relative --abbrev \
                    --ignore-submodules --submodule --decorate --branches --tags --remotes \
                    --no-walk --expand-tabs --notes --format --pretty",
    count: true,
    operands: Operands::Any,
};

const NPM_LIST: Grammar = Grammar {
    switches: "alg",
    long: "--all --long --json --parseable --global --link --package-lock-only",
    long_values: "--depth --omit --include",
    operands: Operands::Any,
    ..EMPTY
};

const RG: Grammar = Grammar {
    switches: "niISsFwxlcvoHNLuUP.0apqVh",
    values: "egtTmABCMjrfdE",
    long: "--line-number --no-line-number --ignore-case --smart-case --case-sensitive \
           --fixed-strings --word-regexp --line-regexp --files --files-with-matches \
           --files-without-match --count --count-matches --invert-match --only-matching \
           --with-filename --no-filename --follow --unrestricted --multiline \
           --multiline-dotall --pcre2 --hidden --no-hidden --null --text --pretty --quiet \
           --no-ignore --no-ignore-vcs --no-ignore-parent --no-ignore-global --no-messages \
           --no-config --heading --no-heading --stats --trim --json --vimgrep --column \
           --no-column --byte-offset --crlf --type-list --version --help --passthru \
           --one-file-system --max-columns-preview --no-require-git --include-zero",
    long_values: "--regexp --glob --iglob --type --type-not --max-count --after-context \
                  --before-context --context --max-columns --threads --replace --file \
                  --max-depth --encoding --sort --sortr --color --colors --engine \
                  --max-filesize --ignore-file --context-separator --type-add",
    operands: Operands::Any,
    ..EMPTY
};

const FD: Grammar = Grammar {
    switches: "HIuisgFaLp01qhV",
    values: "etdESc",
    long: "--hidden --no-ignore --no-ignore-vcs --no-ignore-parent --unrestricted \
           --ignore-case --case-sensitive --glob --regex --fixed-strings --absolute-path \
           --follow --full-path --print0 --quiet --prune --strip-cwd-prefix \
           --one-file-system --version --help",
    long_values: "--extension --type --max-depth --min-depth --exact-depth --exclude --size \
                  --color --max-results --changed-within --changed-before --and",
    operands: Operands::Any,
    ..EMPTY
};

const AG: Grammar = Grammar {
    switches: "ilLwQvcSsnau",
    values: "Gm",
    long: "--ignore-case --files-with-matches --files-without-matches --word-regexp --literal \
           --invert-match --count --smart-case --case-sensitive --hidden --nocolor --nogroup \
           --noheading --nobreak --column --stats",
    long_values: "--ignore --depth --max-count",
    operands: Operands::Any,
    ..EMPTY
};

const DIFF: Grammar = Grammar {
    switches: "abBdEeinNpqrsTtuwyZc",
    values: "UCWxLIF",
    long: "--normal --brief --report-identical-files --unified --context --side-by-side \
           --recursive --new-file --text --ignore-case --ignore-tab-expansion \
           --ignore-trailing-space --ignore-space-change --ignore-all-space \
           --ignore-blank-lines --strip-trailing-cr --minimal --speed-large-files \
           --suppress-common-lines --left-column --show-c-function --no-dereference \
           --expand-tabs --initial-tab",
    long_values: "--width --exclude --exclude-from --label --ignore-matching-lines \
                  --show-function-line --starting-file --tabsize --horizon-lines",
    long_optional: "--color",
    operands: Operands::Any,
    ..EMPTY
};

const FILE: Grammar = Grammar {
    switches: "bLhikNr0I",
    long: "--brief --dereference --no-dereference --mime --mime-type --mime-encoding \
           --keep-going --no-pad --raw --print0 --extension --version --help",
    operands: Operands::Any,
    ..EMPTY
};

const HOSTNAME: Grammar = Grammar {
    switches: "fsdiIA",
    long: "--fqdn --long --short --domain --ip-address --all-ip-addresses --all-fqdns",
    ..EMPTY
};

const PAGER: Grammar = Grammar {
    switches: "NSRFXiIeEMms",
    long: "--LINE-NUMBERS --chop-long-lines --RAW-CONTROL-CHARS --quit-if-one-screen --no-init \
           --ignore-case --quit-at-eof",
    operands: Operands::Any,
    ..EMPTY
};

const INFO: Grammar = Grammar {
    operands: Operands::Any,
    ..EMPTY
};

const DATE: Grammar = Grammar {
    switches: "ujnR",
    values: "dr",
    attached: "I",
    long: "--utc --universal --rfc-email --rfc-2822",
    long_values: "--date --reference --rfc-3339",
    long_optional: "--iso-8601",
    operands: Operands::Any,
    ..EMPTY
};

#[derive(Clone, Copy)]
enum Rule {
    /// No option or operand of this program runs another program, writes, or
    /// changes the shell that later commands in the same line run in.
    AnyArguments,
    StrictFlags,
    Names,
    ManualPage,
    Printf,
    /// The shared read-only check is already an exact list for this entry.
    ReadOnlyList,
    Read(&'static Grammar),
    Write(&'static Grammar),
    GitWrite(&'static Grammar),
    ChangeDirectory,
    Find,
    Date,
    Pager,
}

fn only_strict_flags<S: AsRef<str>>(args: &[S]) -> bool {
    let mut words = args.iter().map(AsRef::as_ref);
    while let Some(word) = words.next() {
        let Some(flags) = word.strip_prefix('-').filter(|flags| !flags.is_empty()) else {
            return false;
        };
        let (switches, named) = match flags.strip_suffix('o') {
            Some(switches) => (switches, true),
            None => (flags, false),
        };
        if !switches.chars().all(|flag| "eufx".contains(flag))
            || (named && !matches!(words.next(), Some("pipefail" | "errexit" | "nounset")))
        {
            return false;
        }
    }
    true
}

const FLOOR: &[(&str, Rule)] = &[
    ("ls", Rule::AnyArguments),
    ("dir", Rule::AnyArguments),
    ("pwd", Rule::AnyArguments),
    ("cat", Rule::AnyArguments),
    ("head", Rule::AnyArguments),
    ("tail", Rule::AnyArguments),
    ("grep", Rule::AnyArguments),
    ("which", Rule::AnyArguments),
    ("whereis", Rule::AnyArguments),
    ("type", Rule::AnyArguments),
    ("echo", Rule::AnyArguments),
    ("printf", Rule::Printf),
    ("cal", Rule::AnyArguments),
    ("uptime", Rule::AnyArguments),
    ("whoami", Rule::AnyArguments),
    ("id", Rule::AnyArguments),
    ("uname", Rule::AnyArguments),
    ("printenv", Rule::AnyArguments),
    ("set", Rule::StrictFlags),
    ("ps", Rule::AnyArguments),
    ("top", Rule::AnyArguments),
    ("htop", Rule::AnyArguments),
    ("df", Rule::AnyArguments),
    ("du", Rule::AnyArguments),
    ("free", Rule::AnyArguments),
    ("vmstat", Rule::AnyArguments),
    ("wc", Rule::AnyArguments),
    ("cut", Rule::AnyArguments),
    ("tr", Rule::AnyArguments),
    ("stat", Rule::AnyArguments),
    ("md5", Rule::AnyArguments),
    ("sha1sum", Rule::AnyArguments),
    ("sha256sum", Rule::AnyArguments),
    ("help", Rule::Names),
    ("env", Rule::ReadOnlyList),
    ("sed", Rule::ReadOnlyList),
    ("sort", Rule::ReadOnlyList),
    ("uniq", Rule::ReadOnlyList),
    ("man", Rule::ManualPage),
    ("git branch", Rule::ReadOnlyList),
    ("git tag", Rule::ReadOnlyList),
    ("git remote", Rule::ReadOnlyList),
    ("cd", Rule::ChangeDirectory),
    ("find", Rule::Find),
    ("date", Rule::Date),
    ("less", Rule::Pager),
    ("more", Rule::Pager),
    ("info", Rule::Read(&INFO)),
    ("rg", Rule::Read(&RG)),
    ("ag", Rule::Read(&AG)),
    ("fd", Rule::Read(&FD)),
    ("diff", Rule::Read(&DIFF)),
    ("file", Rule::Read(&FILE)),
    ("hostname", Rule::Read(&HOSTNAME)),
    ("git status", Rule::Read(&GIT_STATUS)),
    ("git diff", Rule::Read(&GIT_DIFF)),
    ("git log", Rule::Read(&GIT_LOG)),
    ("git show", Rule::Read(&GIT_LOG)),
    ("git stash list", Rule::Read(&GIT_LOG)),
    ("npm list", Rule::Read(&NPM_LIST)),
    ("npm ls", Rule::Read(&NPM_LIST)),
    ("python --version", Rule::Read(&EMPTY)),
    ("node --version", Rule::Read(&EMPTY)),
    ("rustc --version", Rule::Read(&EMPTY)),
    ("cp", Rule::Write(&COPY)),
    ("mv", Rule::Write(&MOVE)),
    ("mkdir", Rule::Write(&MKDIR)),
    ("touch", Rule::Write(&TOUCH)),
    ("git rebase", Rule::GitWrite(&GIT_REBASE)),
    ("git merge", Rule::GitWrite(&GIT_MERGE)),
    ("git cherry-pick", Rule::GitWrite(&GIT_CHERRY_PICK)),
    ("git switch", Rule::GitWrite(&GIT_SWITCH)),
    ("git checkout", Rule::GitWrite(&GIT_CHECKOUT)),
    ("git reset --soft", Rule::GitWrite(&GIT_RESET_SOFT)),
];

/// Trim only the blanks the shell drops; it keeps other Unicode spaces as part
/// of a word.
#[must_use]
pub fn trim_shell_blanks(text: &str) -> &str {
    if cfg!(windows) {
        text.trim_matches([' ', '\t', '\n', '\r'])
    } else {
        text.trim_matches([' ', '\t', '\n'])
    }
}

/// Whether a dash word follows an operand. BSD tools stop reading options at
/// the first operand and take such a word as a path.
fn option_follows_operand(args: &[String], takes_value: impl Fn(&str) -> bool) -> bool {
    let mut operand = false;
    let mut words = args.iter();
    while let Some(word) = words.next() {
        if word == "--" {
            return operand;
        }
        if word.starts_with('-') && word != "-" {
            if operand {
                return true;
            }
            if takes_value(word) {
                words.next();
            }
        } else {
            operand = true;
        }
    }
    false
}

pub(super) fn is_agent_readonly_uniq(tokens: &[String]) -> bool {
    const VALUES: [&str; 6] = [
        "-f",
        "--skip-fields",
        "-s",
        "--skip-chars",
        "-w",
        "--check-chars",
    ];
    !option_follows_operand(&tokens[1..], |word| VALUES.contains(&word))
        && super::agent_text_filter_options_match(
            tokens,
            &[
                "-c",
                "-d",
                "-D",
                "-i",
                "-u",
                "-z",
                "--count",
                "--ignore-case",
                "--repeated",
                "--unique",
                "--zero-terminated",
            ],
            &VALUES,
            1,
        )
}

/// Recognize one command from its full argument list, or return `None` when
/// any part of it needs a reviewer.
#[must_use]
pub fn floor_command(command: &str) -> Option<FloorCommand> {
    let command = trim_shell_blanks(command);
    if contains_shell_composition(command) {
        return None;
    }
    let normalized = if cfg!(windows) {
        exact_windows_text(command, false)?
    } else {
        command.to_string()
    };
    let tokens = shlex::split(&normalized)?;
    let refs = tokens.iter().map(String::as_str).collect::<Vec<_>>();
    if is_codewhale_readonly_invocation(&refs) {
        return Some(FloorCommand::Read);
    }
    let (entry, rule, words) = FLOOR.iter().find_map(|(entry, rule)| {
        let words = entry.split(' ').collect::<Vec<_>>();
        refs.starts_with(&words)
            .then_some((*entry, *rule, words.len()))
    })?;
    let args = &tokens[words..];
    if cfg!(windows)
        && (args.iter().any(|arg| names_a_network_path(arg))
            || (entry != "echo" && expands_a_variable(command)))
    {
        return None;
    }
    if !expansions_only_read(command, cfg!(windows))
        || (cfg!(windows) && windows_arguments_have_effects(entry, args))
    {
        return None;
    }
    match rule {
        Rule::AnyArguments => return Some(FloorCommand::Read),
        Rule::ChangeDirectory => {
            return match args {
                [] => Some(FloorCommand::ChangeDirectory("~".to_string())),
                [dir] if !cfg!(windows) && dir.contains('\\') => None,
                [dir] if !dir.is_empty() && !dir.starts_with('-') => {
                    Some(FloorCommand::ChangeDirectory(dir.clone()))
                }
                _ => None,
            };
        }
        _ => {}
    }
    let literal = lex_readonly_command(&normalized)
        .is_ok_and(|segments| segments.len() == 1 && segments[0].redirects.is_empty());
    if !literal || !globs_keep_the_reading(entry, rule, command, args) {
        return None;
    }
    match rule {
        Rule::AnyArguments | Rule::ChangeDirectory => None,
        Rule::StrictFlags => only_strict_flags(args).then_some(FloorCommand::Read),
        Rule::Names => args
            .iter()
            .all(|arg| {
                arg.starts_with(|ch: char| ch.is_ascii_alphanumeric())
                    && arg
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
            })
            .then_some(FloorCommand::Read),
        Rule::ManualPage => {
            (args.iter().all(|arg| {
                arg.starts_with(|ch: char| ch.is_ascii_alphanumeric() || ch == '-')
                    && arg
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || "-_.+".contains(ch))
            }) && safe_command_arguments_are_read_only(entry, &tokens, args, true))
            .then_some(FloorCommand::Read)
        }
        Rule::Printf => printf_only_prints(args).then_some(FloorCommand::Read),
        Rule::ReadOnlyList => safe_command_arguments_are_read_only(entry, &tokens, args, true)
            .then_some(FloorCommand::Read),
        Rule::Find => (is_agent_readonly_find(&tokens) && find_arguments_are_known(args))
            .then_some(FloorCommand::Read),
        Rule::Date => {
            let parsed = parse(&DATE, args)?;
            parsed
                .operands
                .iter()
                .all(|operand| operand.starts_with('+'))
                .then_some(FloorCommand::Read)
        }
        Rule::Pager => {
            let parsed = parse(&PAGER, args)?;
            (!parsed
                .operands
                .iter()
                .any(|operand| operand.starts_with('+')))
            .then_some(FloorCommand::Read)
        }
        Rule::Read(grammar) => {
            let parsed = parse(grammar, args)?;
            parsed
                .options
                .iter()
                .all(|(name, value)| {
                    !matches!(name.as_str(), "--format" | "--pretty")
                        || value.as_deref().is_none_or(git_format_is_known)
                })
                .then_some(FloorCommand::Read)
        }
        Rule::Write(_) => {
            let paths = workspace_write_paths(entry, args)?;
            (!matches!(entry, "cp" | "mv") || !paths.iter().any(|path| names_hidden_entry(path)))
                .then_some(FloorCommand::WorkspaceWrite(paths))
        }
        Rule::GitWrite(grammar) => {
            let parsed = parse(grammar, args)?;
            (entry != "git checkout" || !parsed.options.is_empty())
                .then_some(FloorCommand::WorkspaceWrite(Vec::new()))
        }
    }
}

fn globs_keep_the_reading(entry: &str, rule: Rule, command: &str, args: &[String]) -> bool {
    if matches!(rule, Rule::Write(_)) {
        return !args.iter().any(|arg| arg.contains(['*', '?', '[', ']']));
    }
    let mut quote = None;
    let mut option = false;
    let mut at_start = true;
    let mut globbed = false;
    let mut globbed_option = false;
    let mut chars = command.chars();
    while let Some(ch) = chars.next() {
        if quote.is_none() && matches!(ch, ' ' | '\t' | '\n') {
            at_start = true;
            option = false;
            continue;
        }
        match ch {
            '\'' | '"' if quote == Some(ch) => {
                quote = None;
                continue;
            }
            '\'' | '"' if quote.is_none() => {
                quote = Some(ch);
                continue;
            }
            '*' if quote.is_none() => {
                globbed = true;
                globbed_option |= option;
            }
            _ => {}
        }
        let shown = if ch == '\\' && quote != Some('\'') && !cfg!(windows) {
            chars.next().unwrap_or(ch)
        } else {
            ch
        };
        if at_start {
            option = shown == '-';
            at_start = false;
        }
    }
    match rule {
        Rule::Read(_) | Rule::Find | Rule::Date | Rule::Pager => !globbed_option,
        Rule::ReadOnlyList if entry == "sort" => !globbed_option,
        _ => !globbed,
    }
}

fn expansions_only_read(command: &str, windows: bool) -> bool {
    if command.contains(['\u{2018}', '\u{2019}', '\u{201A}', '\u{201B}'])
        || command.contains(['\u{201C}', '\u{201D}', '\u{201E}', '\u{201F}'])
        || command.contains("\\\n")
        || command.contains("\\\r")
        || command
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\t' | '\n' | '\r'))
        || (windows
            && command.chars().any(|ch| {
                matches!(ch, '\u{2013}'..='\u{2015}') || (!ch.is_ascii() && ch.is_whitespace())
            }))
    {
        return false;
    }
    let chars = command.chars().collect::<Vec<_>>();
    let name_end = |from: usize| {
        chars[from..]
            .iter()
            .position(|ch| !ch.is_ascii_alphanumeric() && *ch != '_')
            .map_or(chars.len(), |length| from + length)
    };
    let mut double_quoted = false;
    let mut index = 0;
    while let Some(&ch) = chars.get(index) {
        index += 1;
        match ch {
            '\\' if !windows => index += 1,
            '"' => double_quoted = !double_quoted,
            '\'' if !double_quoted => {
                let Some(length) = chars[index..].iter().position(|ch| *ch == '\'') else {
                    return false;
                };
                if !windows && length > 0 && chars[index + length - 1] == '\\' {
                    return false;
                }
                index += length + 1;
            }
            '(' | ')' if !double_quoted => return false,
            '{' | '}' | '@' if windows && !double_quoted => return false,
            '`' => return false,
            '$' => {
                match chars.get(index) {
                    Some(next) if !next.is_ascii() => return false,
                    Some('{') => {
                        let end = name_end(index + 1);
                        if end == index + 1 || chars.get(end) != Some(&'}') {
                            return false;
                        }
                        index = end + 1;
                    }
                    Some(next) if next.is_ascii_alphanumeric() || *next == '_' => {
                        index = name_end(index);
                    }
                    Some('?' | '!' | '$' | '-' | '@' | '*') => index += 1,
                    Some('[' | '(' | '#' | '~' | '=' | '^' | '+' | ':') => return false,
                    Some('\'') if !double_quoted => return false,
                    _ => continue,
                }
                if chars
                    .get(index)
                    .is_some_and(|next| *next == '[' || !next.is_ascii())
                {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

fn printf_escapes_are_plain(format: &str) -> bool {
    let mut rest = format;
    while let Some(at) = rest.find('\\') {
        let escape = &rest[at + 1..];
        let Some(kind) = escape.chars().next() else {
            return false;
        };
        let plain = match kind {
            'n' | 'r' | 't' | 'a' | 'b' | 'f' | 'v' | 'e' | '\\' | '"' | '\'' => true,
            '0' => !escape.trim_start_matches('0').starts_with("45"),
            'x' => !escape.starts_with("x25"),
            _ => false,
        };
        if !plain {
            return false;
        }
        rest = &escape[kind.len_utf8()..];
    }
    true
}

pub(super) fn printf_only_prints(args: &[String]) -> bool {
    let Some((format, operands)) = args.split_first() else {
        return true;
    };
    if format.starts_with('-') || !printf_escapes_are_plain(format) {
        return false;
    }
    let mut numeric = false;
    let mut chars = format.chars();
    while let Some(ch) = chars.next() {
        if ch != '%' {
            continue;
        }
        let conversion = chars.find(|ch| {
            numeric |= *ch == '*';
            !ch.is_ascii_digit()
                && !matches!(
                    ch,
                    '-' | '+'
                        | ' '
                        | '#'
                        | '\''
                        | '.'
                        | '*'
                        | '$'
                        | 'h'
                        | 'l'
                        | 'j'
                        | 'z'
                        | 't'
                        | 'L'
                )
        });
        match conversion {
            Some('s' | 'b' | 'q' | 'c' | '%') => {}
            Some(
                'd' | 'i' | 'o' | 'u' | 'x' | 'X' | 'e' | 'E' | 'f' | 'F' | 'g' | 'G' | 'a' | 'A',
            ) => numeric = true,
            _ => return false,
        }
    }
    !numeric
        || !operands
            .iter()
            .any(|arg| arg.contains(['=', '[']) || arg.contains("++") || arg.contains("--"))
}

fn windows_arguments_have_effects(entry: &str, args: &[String]) -> bool {
    let stores = |arg: &String| {
        let lower = arg.to_ascii_lowercase();
        let Some(name) = lower.strip_prefix(['-', '\u{2013}', '\u{2014}', '\u{2015}']) else {
            return false;
        };
        let name = name.split(':').next().unwrap_or_default();
        matches!(name, "ov" | "pv" | "ev" | "wv" | "iv")
            || ["outv", "pi", "errorv", "warningv", "informationv"]
                .iter()
                .any(|prefix| name.starts_with(prefix))
    };
    match entry {
        "sort" => args.iter().any(|arg| arg.starts_with('/') || stores(arg)),
        "ls" | "dir" | "pwd" | "cat" | "echo" | "type" | "ps" | "man" | "diff" | "more" | "cp"
        | "mv" | "mkdir" => args.iter().any(stores),
        _ => false,
    }
}

/// Every path `cp`, `mv`, `mkdir` or `touch` takes, including the target
/// directory, or `None` when an option is unrecognized or a path is not
/// workspace-relative.
pub(super) fn workspace_write_paths(verb: &str, args: &[String]) -> Option<Vec<String>> {
    let grammar = FLOOR.iter().find_map(|(entry, rule)| match rule {
        Rule::Write(grammar) if *entry == verb => Some(*grammar),
        _ => None,
    })?;
    let parsed = parse(grammar, args)?;
    let takes_value = |word: &str| match word.strip_prefix("--") {
        Some(_) => grammar
            .long_values
            .split_whitespace()
            .any(|name| name == word),
        None => word
            .chars()
            .skip(1)
            .find(|ch| grammar.values.contains(*ch) || grammar.attached.contains(*ch))
            .is_some_and(|ch| grammar.values.contains(ch) && word.ends_with(ch)),
    };
    if parsed.operands.is_empty() || (!cfg!(windows) && option_follows_operand(args, takes_value)) {
        return None;
    }
    let target = parsed
        .options
        .iter()
        .rev()
        .find(|(name, _)| {
            matches!(verb, "cp" | "mv") && matches!(name.as_str(), "-t" | "--target-directory")
        })
        .and_then(|(_, value)| value.clone());
    if matches!(verb, "cp" | "mv") && target.is_none() && parsed.operands.len() < 2 {
        return None;
    }
    let recursive = verb == "cp"
        && parsed.options.iter().any(|(name, _)| {
            matches!(
                name.as_str(),
                "-r" | "-R" | "-a" | "--recursive" | "--archive"
            )
        });
    let destination = target.as_ref().or(parsed.operands.last())?;
    if recursive
        && destination
            .split(['/', '\\'])
            .all(|part| part.is_empty() || part == ".")
    {
        return None;
    }
    let mut paths = parsed
        .options
        .into_iter()
        .filter(|(name, _)| !matches!(name.as_str(), "-m" | "--mode" | "-d" | "--date"))
        .filter_map(|(_, value)| value)
        .collect::<Vec<_>>();
    paths.extend(parsed.operands);
    paths
        .iter()
        .all(|path| path_is_workspace_relative(path) && (cfg!(windows) || !path.contains('\\')))
        .then_some(paths)
}

struct Parsed {
    options: Vec<(String, Option<String>)>,
    operands: Vec<String>,
}

fn parse(grammar: &Grammar, args: &[String]) -> Option<Parsed> {
    let listed = |names: &str, name: &str| names.split_whitespace().any(|entry| entry == name);
    let mut parsed = Parsed {
        options: Vec::new(),
        operands: Vec::new(),
    };
    let mut options = true;
    let mut index = 0;
    while let Some(token) = args.get(index) {
        index += 1;
        if options && token == "--" {
            options = false;
            continue;
        }
        if !options || !token.starts_with('-') || token == "-" {
            parsed.operands.push(token.clone());
            continue;
        }
        let mut next_value = || {
            let value = args.get(index)?;
            index += 1;
            (!value.starts_with('-')).then(|| value.clone())
        };
        if token.starts_with("--") {
            let (name, inline) = match token.split_once('=') {
                Some((name, value)) => (name, Some(value.to_string())),
                None => (token.as_str(), None),
            };
            let value = if listed(grammar.long, name) {
                if inline.is_some() {
                    return None;
                }
                None
            } else if listed(grammar.long_values, name) {
                Some(match inline {
                    Some(value) => value,
                    None => next_value()?,
                })
            } else if listed(grammar.long_optional, name) {
                inline
            } else {
                return None;
            };
            parsed.options.push((name.to_string(), value));
            continue;
        }
        let cluster = &token[1..];
        if grammar.count && cluster.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        for (at, ch) in cluster.char_indices() {
            let rest = &cluster[at + ch.len_utf8()..];
            let name = format!("-{ch}");
            if grammar.switches.contains(ch) {
                parsed.options.push((name, None));
            } else if grammar.values.contains(ch) {
                let value = if rest.is_empty() {
                    next_value()?
                } else {
                    rest.to_string()
                };
                parsed.options.push((name, Some(value)));
                break;
            } else if grammar.attached.contains(ch) {
                parsed
                    .options
                    .push((name, (!rest.is_empty()).then(|| rest.to_string())));
                break;
            } else {
                return None;
            }
        }
    }
    let operands_fit = match grammar.operands {
        Operands::None => parsed.operands.is_empty(),
        Operands::Any | Operands::Paths => true,
        Operands::AtMostOne => parsed.operands.len() <= 1,
    };
    operands_fit.then_some(parsed)
}

/// Every word that starts with `-` must be a listed test, whatever position it
/// holds, so a pattern can never be mistaken for an unlisted action.
fn find_arguments_are_known(args: &[String]) -> bool {
    const TESTS: &str = "-H -L -P -E -a -and -o -or -not -name -iname -path -ipath -wholename \
        -iwholename -regex -iregex -regextype -type -xtype -size -empty -newer -anewer -cnewer \
        -mtime -mmin -atime -amin -ctime -cmin -perm -user -group -uid -gid -nouser -nogroup \
        -links -inum -samefile -lname -ilname -readable -writable -executable -true -false \
        -maxdepth -mindepth -depth -d -mount -xdev -prune -quit -print -print0 -printf -ls \
        -follow -daystart";
    let mut previous = "";
    for arg in args {
        let known = !arg.starts_with('-')
            || TESTS.split_whitespace().any(|test| test == arg)
            || arg[1..].starts_with(|ch: char| ch.is_ascii_digit())
            || previous == "-perm";
        if !known {
            return false;
        }
        previous = arg;
    }
    true
}

/// `%G…` placeholders run the configured signature program, and an unlisted
/// name can be a configured alias for a format that contains one.
fn git_format_is_known(value: &str) -> bool {
    if matches!(
        value,
        "oneline"
            | "short"
            | "medium"
            | "full"
            | "fuller"
            | "reference"
            | "raw"
            | "email"
            | "mboxrd"
    ) {
        return true;
    }
    if !value.contains('%') && !value.starts_with("format:") && !value.starts_with("tformat:") {
        return false;
    }
    let mut chars = value.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '%' {
            continue;
        }
        if matches!(chars.peek(), Some('+' | '-' | ' ')) {
            chars.next();
            if chars.peek() == Some(&'%') {
                return false;
            }
        }
        if chars.next() == Some('G') {
            return false;
        }
    }
    true
}

pub(super) fn path_is_workspace_relative(path: &str) -> bool {
    if path.is_empty()
        || path.starts_with('~')
        || path.contains(['$', '\0'])
        || (cfg!(windows) && path.contains([':', ',']))
    {
        return false;
    }
    let normalized = path.replace('\\', "/");
    let bytes = normalized.as_bytes();
    let drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    !normalized.starts_with('/') && !drive && !normalized.split('/').any(|part| part == "..")
}

/// A copied or moved `.github` or `.cargo` carries its contents to a place the
/// words alone do not show.
fn names_hidden_entry(path: &str) -> bool {
    path.split(['/', '\\'])
        .any(|part| part.starts_with('.') && part != ".")
}

/// True when `arg` is `option`, `option=value`, or a prefix of `option` of at
/// least `shortest` bytes, which GNU and Git parsers accept as the same option.
pub(super) fn is_long_option(arg: &str, option: &str, shortest: usize) -> bool {
    let name = arg.split_once('=').map_or(arg, |(name, _)| name);
    name.len() >= shortest && option.starts_with(name)
}

#[cfg(test)]
mod tests {
    use super::super::{SafetyLevel, analyze_command};
    use super::{
        FloorCommand, expansions_only_read, floor_command, windows_arguments_have_effects,
    };

    #[test]
    fn commands_that_change_the_shell_are_not_on_the_floor() {
        for command in [
            "printf -v PATH %s ./x",
            "printf -v GIT_EXTERNAL_DIFF %s x",
            "printf -vPATH %s x",
            "printf '-v' PATH x",
            "printf -- '%s' x",
            "printf {-v,PATH,x}",
            "printf *",
            "printf $F PATH",
            "printf 'x%n' PATH",
            "printf '%-5n' PATH",
            "printf '%1$n' PATH",
            "printf %d PATH=7",
            "printf '%*s' PATH++ x",
            "printf 'x\\u0025n' PATH",
            "printf 'x\\U00000025n' PATH",
            "printf 'x\\x25n' PATH",
            "printf 'x\\045n' PATH",
            "printf 'x\\0045n' PATH",
            "printf x* PATH",
            "printf %d P*",
            "set -a",
            "set -euao pipefail",
            "set -o allexport",
            "set -euo",
            "set -euo pipefail x",
            "set PATH=x",
            "set -- a",
            "export PATH=x",
            "PATH=x",
            "PATH=x ls",
            "alias ls=./x",
            "unset PATH",
            "help ./x",
            "help '&x'",
            "echo ${PATH::=x}",
            "echo \"${PATH:=x}\"",
            "echo $[PATH=1]",
            "echo $((PATH=1))",
            "echo $x[PATH=1]",
            "echo ${x[PATH=1]}",
            "ls *(e:x:)",
            "echo $\u{e9}[PATH=1]",
            "echo \"$\u{e9}[PATH=1]\"",
            "echo $a\u{e9}[PATH=1]",
            "echo \"$a\u{e9}[PATH=1]\"",
            "echo \"$\\\n(touch x)\"",
            "echo '\\' '(touch x) ''\\'",
            "echo '\u{2018} (ni x) \u{2018}'",
            "man ./m\\$\\(touch\\ x\\).1",
            "man ./page.1",
            "man 'a b'",
            "man -P ./x ls",
            "cp a ou*",
            "cp src/*.rs out",
            "cp -t*/etc2 a",
            "touch 'a?'",
            "uniq a*",
            "git log --format=%h*",
            "rg --pre* foo",
            "rg '-'-pre* foo",
            "cd ${PATH::=x}",
        ] {
            assert_eq!(floor_command(command), None, "{command}");
        }
        for command in [
            "printf '%s\\n' hi",
            "printf hi",
            "printf '%s=%d\\n' a 5",
            "printf '100%%\\n'",
            "printf '%-10s|%5.2f\\n' x 1.5",
            "set",
            "set -e",
            "set -euo pipefail",
            "help",
            "help cd",
            "echo $HOME",
            "echo \"$HOME\" $?",
            "printf '\\033[31m%s\\033[0m\\n' hi",
            "man ls",
            "man 3 printf",
            "man git-log",
            "ls src/*",
            "wc -l a*",
            "rg -g '*.rs' foo a*",
            "find . -name '*.rs'",
            "echo 'cost $5 (net)'",
            "grep -n \"foo$\" a",
            "grep -E '(a|b)$' a",
        ] {
            assert_eq!(
                floor_command(command),
                Some(FloorCommand::Read),
                "{command}"
            );
        }
    }

    #[test]
    fn text_the_shell_splits_differently_is_not_recognized() {
        for command in [
            "git log --format='%+%G?'",
            "git log --format=%h\u{c}x*",
            "rg a\u{b}b",
        ] {
            assert_eq!(floor_command(command), None, "{command:?}");
        }
        assert!(!expansions_only_read("cp a b \u{2013}Recurse", true));
        assert!(!expansions_only_read("cp a b\u{a0}c", true));
        assert!(!expansions_only_read("cp a b\u{a0}", true));
        assert!(expansions_only_read("echo \u{4f60}\u{3000}\u{597d}", false));
    }

    #[cfg(not(windows))]
    #[test]
    fn a_backslash_cannot_hide_a_word_or_a_destination() {
        for command in [
            r#"rg e:\"x --pre=./x e:\" ."#,
            r#"git diff e:\"x --output=a e:\""#,
            r"cp 'a\b' out",
            r"cp -r 's\d' out",
            r"mv 'a\b' out",
            r"cd 'e:\l'",
            "uniq names.txt -c",
            "uniq names.txt -d",
            "cp a b -v",
            "mv a b -v",
            "cp a -f out",
            "cp a b -- c",
            "touch a -c",
            "touch a -m",
            "mkdir a -p",
            r"cd '\\?\l'",
            r"printf 'e:\u0025n' PATH",
            r"printf 'e:\u0025d' PATH=7",
            r"printf '\\?\u0025n' PATH",
        ] {
            assert_eq!(floor_command(command), None, "{command}");
        }
        assert!(
            crate::command_safety::agent_readonly_verdict(r#"rg e:\"x --pre=./x e:\" ."#).is_err()
        );
        assert!(floor_command(r"rg 'e:\s+x' src").is_some());
        for command in [
            "uniq -c names.txt",
            "uniq -f 1 names.txt",
            "cp -v a b",
            "cp -- a b",
            "touch -d 2020-01-01 a",
            "mkdir -m 755 -p a",
        ] {
            assert!(floor_command(command).is_some(), "{command}");
        }
        assert_eq!(
            floor_command("touch a\u{a0}"),
            Some(FloorCommand::WorkspaceWrite(vec!["a\u{a0}".to_string()]))
        );
        assert!(crate::command_safety::agent_readonly_verdict("uniq names.txt -c").is_err());
        for command in ["printf 'x%n' PATH", r"printf 'e:\u0025n' PATH; uptime"] {
            assert!(
                crate::command_safety::agent_readonly_verdict(command).is_err(),
                "{command}"
            );
        }
        assert!(crate::command_safety::agent_readonly_verdict("printf '%s\\n' a").is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn windows_commands_are_judged_by_the_words_windows_passes() {
        use crate::command_safety::is_parallel_readonly_command;
        for command in [
            r#"rg e:\"x --pre=./x e:\" ."#,
            r"rg foo\ --pre=./x .",
            r#"rg "a"--pre=./x ."#,
            r#"rg 'a b" --pre=./x "c' ."#,
            "rg a\u{a0}--pre=./x .",
            r"git log a\ --output=x",
            r"type \\host\s\x",
            r"rg x \\host\s",
            r"cat a,\\host\s\x",
            r"rg -f\\host\s\x .",
            r"cat -Path:\\host\s",
            "git log -L1,5:src/a.rs",
            r"cat $x\\host\s",
            r"cat $x\$x\host\s",
            r"dir $env:LOGONSERVER\sysvol",
            r#"rg b, "a --pre=./x c" ."#,
            r"git log --cc a\ --output=x",
            r"mkdir ..\..\evil",
            r"cp a ..\out",
            "touch a\u{a0}",
        ] {
            assert_eq!(floor_command(command), None, "{command}");
            assert!(!is_parallel_readonly_command(command), "{command}");
        }
        for command in [
            r#"rg "a b" src\lib"#,
            r"cat src\main.rs",
            "rg foo crates/",
            r"git diff src\main.rs",
        ] {
            assert_eq!(
                floor_command(command),
                Some(FloorCommand::Read),
                "{command}"
            );
            assert!(is_parallel_readonly_command(command), "{command}");
        }
        for command in [r"rg \--pre=./x .", r"git log \--output=x"] {
            assert_eq!(
                floor_command(command),
                Some(FloorCommand::Read),
                "{command}"
            );
            assert!(!is_parallel_readonly_command(command), "{command}");
        }
        assert_eq!(
            floor_command(r"cp a sub\b"),
            Some(FloorCommand::WorkspaceWrite(vec![
                "a".to_string(),
                r"sub\b".to_string()
            ]))
        );
        assert_eq!(
            floor_command(r"cd sub\b"),
            Some(FloorCommand::ChangeDirectory(r"sub\b".to_string()))
        );
    }

    #[test]
    fn powershell_forms_that_run_code_are_recognized() {
        for command in [
            "echo @{a=./x.ps1}",
            "echo @{a=ni x}",
            "cd @{a=./x.ps1}",
            "echo {ni x}",
            "echo @x",
            "echo \u{201c}$(ni x)\u{201d}",
        ] {
            assert!(!expansions_only_read(command, true), "{command}");
        }
        for command in ["echo hi", "echo 'a@b {c}'", "echo \"$x @ {y}\"", "ls src\\"] {
            assert!(expansions_only_read(command, true), "{command}");
        }
    }

    #[test]
    fn windows_parameters_that_store_or_write_are_recognized() {
        let has_effects = |entry: &str, args: &[&str]| {
            let args = args.iter().map(ToString::to_string).collect::<Vec<_>>();
            windows_arguments_have_effects(entry, &args)
        };
        assert!(has_effects("ls", &["-OutVariable", "x"]));
        assert!(has_effects("echo", &["a", "-ov:x"]));
        assert!(has_effects("echo", &["a", "-pipe", "x"]));
        assert!(has_effects("cp", &["-pv", "x", "a", "b"]));
        assert!(has_effects("sort", &["a", "/O", "b"]));
        assert!(!has_effects("ls", &["-la", "src"]));
        assert!(!has_effects("grep", &["-iv", "x", "a"]));
        assert!(!has_effects("sort", &["-n", "a"]));
    }

    #[test]
    fn options_that_run_programs_are_not_on_the_floor() {
        for command in [
            "git rebase --exec 'touch x' HEAD~1",
            "git rebase --exec='touch x' HEAD~1",
            "git rebase --exe 'touch x' HEAD~1",
            "git rebase -x 'touch x' HEAD~1",
            "git rebase -qx 'touch x' HEAD~1",
            "git rebase '-xtouch x' HEAD~1",
            "git rebase HEAD~1 -x 'touch x'",
            "git rebase -i HEAD~2",
            "git rebase -s ./x HEAD~1",
            "git merge -s x topic",
            "git merge --strategy=x topic",
            "git reset --soft --hard HEAD~1",
            "git reset --soft --har HEAD~1",
            "git diff --ext-diff",
            "git diff --ext",
            "git diff --textconv",
            "git diff --textc",
            "git diff --output=x",
            "git log -p --ext-diff -1",
            "git log --show-signature -1",
            "git log --format=%G?",
            "git log '--pretty=format:%h %+GK'",
            "git log --pretty=custom",
            "git show --ext-diff HEAD",
            "git show --outpu=x HEAD",
            "git -c core.pager=x log",
            "file --compile -m magic",
            "file -C -m magic",
            "file -bC",
            "rg --pre ./x foo",
            "rg --pre=./x foo",
            "rg --hostname-bin ./x foo",
            "rg -z foo",
            "rg foo *",
            "fd -x rm",
            "fd -Hx rm",
            "fd -X rm",
            "ag --pager ./x foo",
            "find . -exec rm {} +",
            "find . -fprintf x %p",
            "less '+!touch x' a",
            "less -k keys a",
            "less -Olog a",
            "info --output=x ls",
            "date 010100002030",
            "date -s tomorrow",
            "hostname -F x",
            "hostname newname",
            "node --version -e 'x'",
            "env ./x",
        ] {
            assert_eq!(floor_command(command), None, "{command}");
        }
    }

    #[test]
    fn installers_builds_and_disguised_programs_are_not_on_the_floor() {
        for command in [
            "pip install x",
            "pip install ./x",
            "pip uninstall x",
            "npm install",
            "npm install ./x",
            "npm ci",
            "npm update",
            "npm outdated",
            "npm ls --prefix x",
            "cmake -P x.cmake",
            "cmake -B build -S .",
            "ninja",
            "make",
            "cargo build",
            "cargo run",
            "git add .",
            "git commit -m x",
            "git restore .",
            "git checkout main",
            "./ls",
            "./cp a b",
            "/bin/cp a b",
            "bin/git status",
            "LD_PRELOAD=./x.so cp a b",
            "env LD_PRELOAD=./x.so cp a b",
            "nice cp a b",
            "sh -c 'cp a b'",
            "unknown",
        ] {
            assert_eq!(floor_command(command), None, "{command}");
        }
    }

    #[test]
    fn target_directory_is_read_in_every_spelling() {
        for option in [
            "-tout",
            "-t out",
            "-vtout",
            "-fvt out",
            "--target-directory=out",
            "--target-directory out",
        ] {
            for verb in ["cp", "mv"] {
                let command = format!("{verb} {option} a.txt");
                assert_eq!(
                    floor_command(&command),
                    Some(FloorCommand::WorkspaceWrite(vec![
                        "out".to_string(),
                        "a.txt".to_string()
                    ])),
                    "{command}"
                );
            }
        }
        for option in [
            "-t/etc",
            "-vt/etc",
            "-vt /etc",
            "-ft../x",
            "-t~/x",
            "-t~root/x",
            "--target-directory=/etc",
            "--target-directory /etc",
            "--target-dir=/etc",
            "--t=/etc",
            "--t=out",
            "-t",
        ] {
            for verb in ["cp", "mv"] {
                let command = format!("{verb} a.txt {option}");
                assert_eq!(floor_command(&command), None, "{command}");
                assert_eq!(
                    analyze_command(&command).level,
                    SafetyLevel::RequiresApproval,
                    "{command}"
                );
            }
        }
        for command in [
            "cp -- -t/etc/x out",
            "cp a.txt b.txt",
            "cp -r src out",
            "mkdir -p a/b c",
            "mkdir -m 755 a",
            "touch a.txt",
        ] {
            assert!(
                matches!(
                    floor_command(command),
                    Some(FloorCommand::WorkspaceWrite(_))
                ),
                "{command}"
            );
        }
        for command in [
            "cp -r tree/. .",
            "cp -a tree ./",
            "cp --parents a b",
            "mv tree/.github .",
            "cp config.toml .cargo",
            "cp a.txt",
            "cp a {b,/etc/x}",
            "mkdir /etc/x",
            "touch ~/x",
            "touch -r /etc/x a",
        ] {
            assert_eq!(floor_command(command), None, "{command}");
        }
    }

    #[test]
    fn ordinary_commands_stay_on_the_floor() {
        for command in [
            "ls",
            "ls -la src",
            "ls *.rs",
            "pwd",
            "cat README.md",
            "head -n 5 a",
            "grep -rn foo src",
            "echo hi",
            "date",
            "date -u +%Y",
            "find . -name '*.rs' -type f -mtime -7",
            "find src -perm -u+x -print",
            "rg -n foo src",
            "rg -uu --glob '*.rs' foo",
            "rg -A3 -B 2 foo",
            "fd -e rs -H foo",
            "diff -u a b",
            "diff -U5 a b",
            "file a.bin",
            "less a.txt",
            "git status",
            "git status -sb",
            "git status --porcelain=v2 -uno",
            "git diff HEAD",
            "git diff --stat HEAD",
            "git diff --cached -U0 -- src",
            "git diff -M90% main...HEAD",
            "git log -1",
            "git log --oneline -n 5",
            "git log -5 --format='%h %an %ad' --date=short",
            "git log --pretty=format:'%C(yellow)%h%Creset %s'",
            "git log --graph --decorate --all --since=2.weeks",
            "git log -L 1,5:src/a.rs",
            "git show HEAD",
            "git show --stat HEAD~1",
            "git branch -a",
            "git remote -v",
            "git stash list",
            "npm ls --depth=0",
            "python --version",
        ] {
            assert_eq!(
                floor_command(command),
                Some(FloorCommand::Read),
                "{command}"
            );
        }
        for command in [
            "git switch main",
            "git switch -c topic origin/main",
            "git checkout -b topic",
            "git merge --no-ff topic -m 'merge topic'",
            "git merge --abort",
            "git rebase main",
            "git rebase --onto main a b",
            "git rebase --continue",
            "git cherry-pick -x abc123",
            "git reset --soft HEAD~1",
        ] {
            assert_eq!(
                floor_command(command),
                Some(FloorCommand::WorkspaceWrite(Vec::new())),
                "{command}"
            );
        }
        assert_eq!(
            floor_command("cd src"),
            Some(FloorCommand::ChangeDirectory("src".to_string()))
        );
    }
}
