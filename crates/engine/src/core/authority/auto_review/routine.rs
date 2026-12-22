use super::option_values::copied_entries;
use crate::core::authority::resolve_deepest_existing;
use crate::tools::spec::normalize_path;
use codewhale_execpolicy::command_safety::{
    FloorCommand, SafetyLevel, analyze_command, floor_command, platform_command_words,
    windows_words_stay_local,
};
use serde_json::Value;
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Copy)]
enum Arity {
    Bool,
    Word,
    Num,
    Path,
}

type Flags = &'static [(&'static str, Arity)];

#[derive(Clone, Copy)]
enum Pos {
    None,
    Operands,
    Targets(&'static [&'static str]),
}

struct Spec {
    flags: Flags,
    pos: Pos,
    harness: Option<&'static Spec>,
    lints: bool,
}

const LIBTEST: Spec = Spec {
    flags: &[
        ("--nocapture", Arity::Bool),
        ("--show-output", Arity::Bool),
        ("--ignored", Arity::Bool),
        ("--include-ignored", Arity::Bool),
        ("--exact", Arity::Bool),
        ("--quiet", Arity::Bool),
        ("-q", Arity::Bool),
        ("--list", Arity::Bool),
        ("--test-threads", Arity::Num),
        ("--skip", Arity::Word),
    ],
    pos: Pos::Operands,
    harness: None,
    lints: false,
};

const CLIPPY_LINTS: Spec = Spec {
    flags: &[("--no-deps", Arity::Bool)],
    pos: Pos::None,
    harness: None,
    lints: true,
};

const NODE_HARNESS: Spec = Spec {
    flags: &[
        ("--ci", Arity::Bool),
        ("--coverage", Arity::Bool),
        ("--silent", Arity::Bool),
        ("--verbose", Arity::Bool),
        ("--bail", Arity::Bool),
        ("--runInBand", Arity::Bool),
        ("--watch", Arity::Word),
        ("--watchAll", Arity::Word),
    ],
    pos: Pos::Operands,
    harness: None,
    lints: false,
};

const NEXTEST_FILTERS: Spec = Spec {
    flags: &[],
    pos: Pos::Operands,
    harness: None,
    lints: false,
};

const CARGO_FLAGS: Flags = &[
    ("--release", Arity::Bool),
    ("-r", Arity::Bool),
    ("--workspace", Arity::Bool),
    ("--all", Arity::Bool),
    ("--all-targets", Arity::Bool),
    ("--all-features", Arity::Bool),
    ("--no-default-features", Arity::Bool),
    ("--lib", Arity::Bool),
    ("--bins", Arity::Bool),
    ("--tests", Arity::Bool),
    ("--benches", Arity::Bool),
    ("--examples", Arity::Bool),
    ("--doc", Arity::Bool),
    ("--no-run", Arity::Bool),
    ("--locked", Arity::Bool),
    ("--frozen", Arity::Bool),
    ("--offline", Arity::Bool),
    ("--quiet", Arity::Bool),
    ("-q", Arity::Bool),
    ("--verbose", Arity::Bool),
    ("-v", Arity::Bool),
    ("--no-fail-fast", Arity::Bool),
    ("--keep-going", Arity::Bool),
    ("-p", Arity::Word),
    ("--package", Arity::Word),
    ("--exclude", Arity::Word),
    ("--bin", Arity::Word),
    ("--test", Arity::Word),
    ("--example", Arity::Word),
    ("--bench", Arity::Word),
    ("--features", Arity::Word),
    ("-F", Arity::Word),
    ("--target", Arity::Word),
    ("--profile", Arity::Word),
    ("--color", Arity::Word),
    ("--message-format", Arity::Word),
    ("--jobs", Arity::Num),
    ("-j", Arity::Num),
    ("--manifest-path", Arity::Path),
];

const CARGO_TEST: Spec = Spec {
    flags: CARGO_FLAGS,
    pos: Pos::Operands,
    harness: Some(&LIBTEST),
    lints: false,
};

const CARGO_BUILD: Spec = Spec {
    flags: CARGO_FLAGS,
    pos: Pos::None,
    harness: None,
    lints: false,
};

const CARGO_CLIPPY: Spec = Spec {
    flags: CARGO_FLAGS,
    pos: Pos::None,
    harness: Some(&CLIPPY_LINTS),
    lints: false,
};

const CARGO_DOC: Spec = Spec {
    flags: &[
        ("--no-deps", Arity::Bool),
        ("--document-private-items", Arity::Bool),
        ("--release", Arity::Bool),
        ("--workspace", Arity::Bool),
        ("--all", Arity::Bool),
        ("--all-features", Arity::Bool),
        ("--no-default-features", Arity::Bool),
        ("--lib", Arity::Bool),
        ("--bins", Arity::Bool),
        ("--examples", Arity::Bool),
        ("--locked", Arity::Bool),
        ("--frozen", Arity::Bool),
        ("--offline", Arity::Bool),
        ("--quiet", Arity::Bool),
        ("-q", Arity::Bool),
        ("--verbose", Arity::Bool),
        ("-v", Arity::Bool),
        ("--keep-going", Arity::Bool),
        ("-p", Arity::Word),
        ("--package", Arity::Word),
        ("--exclude", Arity::Word),
        ("--features", Arity::Word),
        ("-F", Arity::Word),
        ("--jobs", Arity::Num),
        ("-j", Arity::Num),
        ("--manifest-path", Arity::Path),
    ],
    pos: Pos::None,
    harness: None,
    lints: false,
};

const RUSTFMT: Spec = Spec {
    flags: &[("--check", Arity::Bool)],
    pos: Pos::None,
    harness: None,
    lints: false,
};

const CARGO_FMT: Spec = Spec {
    flags: &[
        ("--all", Arity::Bool),
        ("--check", Arity::Bool),
        ("--quiet", Arity::Bool),
        ("-q", Arity::Bool),
        ("--verbose", Arity::Bool),
        ("-v", Arity::Bool),
        ("-p", Arity::Word),
        ("--package", Arity::Word),
        ("--manifest-path", Arity::Path),
    ],
    pos: Pos::None,
    harness: Some(&RUSTFMT),
    lints: false,
};

const NEXTEST: Spec = Spec {
    flags: &[
        ("--release", Arity::Bool),
        ("--workspace", Arity::Bool),
        ("--all-targets", Arity::Bool),
        ("--lib", Arity::Bool),
        ("--bins", Arity::Bool),
        ("--tests", Arity::Bool),
        ("--locked", Arity::Bool),
        ("--frozen", Arity::Bool),
        ("--offline", Arity::Bool),
        ("--no-fail-fast", Arity::Bool),
        ("--no-run", Arity::Bool),
        ("--no-default-features", Arity::Bool),
        ("--all-features", Arity::Bool),
        ("-p", Arity::Word),
        ("--package", Arity::Word),
        ("--features", Arity::Word),
        ("-F", Arity::Word),
        ("--profile", Arity::Word),
        ("--run-ignored", Arity::Word),
        ("--status-level", Arity::Word),
        ("--final-status-level", Arity::Word),
        ("--color", Arity::Word),
        ("--jobs", Arity::Num),
        ("-j", Arity::Num),
        ("--test-threads", Arity::Num),
    ],
    pos: Pos::Operands,
    harness: Some(&NEXTEST_FILTERS),
    lints: false,
};

const PYTEST: Spec = Spec {
    flags: &[
        ("-v", Arity::Bool),
        ("-vv", Arity::Bool),
        ("-vvv", Arity::Bool),
        ("-q", Arity::Bool),
        ("-qq", Arity::Bool),
        ("-x", Arity::Bool),
        ("-s", Arity::Bool),
        ("-l", Arity::Bool),
        ("--lf", Arity::Bool),
        ("--ff", Arity::Bool),
        ("--nf", Arity::Bool),
        ("--sw", Arity::Bool),
        ("--co", Arity::Bool),
        ("--collect-only", Arity::Bool),
        ("--disable-warnings", Arity::Bool),
        ("--no-header", Arity::Bool),
        ("--no-summary", Arity::Bool),
        ("--strict-markers", Arity::Bool),
        ("--showlocals", Arity::Bool),
        ("-ra", Arity::Bool),
        ("-rA", Arity::Bool),
        ("-rf", Arity::Bool),
        ("-rs", Arity::Bool),
        ("-rx", Arity::Bool),
        ("-rE", Arity::Bool),
        ("--tb", Arity::Word),
        ("--color", Arity::Word),
        ("--capture", Arity::Word),
        ("-k", Arity::Word),
        ("-m", Arity::Word),
        ("--deselect", Arity::Word),
        ("-n", Arity::Word),
        ("--maxfail", Arity::Num),
        ("--durations", Arity::Num),
        ("--ignore", Arity::Path),
    ],
    pos: Pos::Operands,
    harness: None,
    lints: false,
};

const UNITTEST: Spec = Spec {
    flags: &[
        ("-v", Arity::Bool),
        ("-q", Arity::Bool),
        ("-f", Arity::Bool),
        ("-b", Arity::Bool),
        ("-c", Arity::Bool),
        ("-l", Arity::Bool),
        ("--verbose", Arity::Bool),
        ("--quiet", Arity::Bool),
        ("--failfast", Arity::Bool),
        ("--buffer", Arity::Bool),
        ("--catch", Arity::Bool),
        ("--locals", Arity::Bool),
        ("-k", Arity::Word),
        ("-p", Arity::Word),
        ("-s", Arity::Path),
        ("-t", Arity::Path),
    ],
    pos: Pos::Operands,
    harness: None,
    lints: false,
};

const NODE_PM: Spec = Spec {
    flags: &[
        ("--silent", Arity::Bool),
        ("--if-present", Arity::Bool),
        ("--ignore-scripts", Arity::Bool),
        ("--recursive", Arity::Bool),
        ("-r", Arity::Bool),
    ],
    pos: Pos::None,
    harness: Some(&NODE_HARNESS),
    lints: false,
};

const BUN_TEST: Spec = Spec {
    flags: &[
        ("--bail", Arity::Bool),
        ("--coverage", Arity::Bool),
        ("--timeout", Arity::Num),
        ("--rerun-each", Arity::Num),
        ("-t", Arity::Word),
        ("--test-name-pattern", Arity::Word),
    ],
    pos: Pos::Operands,
    harness: None,
    lints: false,
};

const GO_TEST: Spec = Spec {
    flags: &[
        ("-v", Arity::Bool),
        ("-race", Arity::Bool),
        ("-short", Arity::Bool),
        ("-cover", Arity::Bool),
        ("-failfast", Arity::Bool),
        ("-json", Arity::Bool),
        ("-benchmem", Arity::Bool),
        ("-run", Arity::Word),
        ("-skip", Arity::Word),
        ("-tags", Arity::Word),
        ("-timeout", Arity::Word),
        ("-bench", Arity::Word),
        ("-benchtime", Arity::Word),
        ("-shuffle", Arity::Word),
        ("-vet", Arity::Word),
        ("-count", Arity::Num),
        ("-parallel", Arity::Num),
        ("-p", Arity::Num),
    ],
    pos: Pos::Operands,
    harness: None,
    lints: false,
};

const GO_BUILD: Spec = Spec {
    flags: &[
        ("-v", Arity::Bool),
        ("-race", Arity::Bool),
        ("-trimpath", Arity::Bool),
        ("-tags", Arity::Word),
        ("-p", Arity::Num),
    ],
    pos: Pos::Operands,
    harness: None,
    lints: false,
};

const GO_VET: Spec = Spec {
    flags: &[("-v", Arity::Bool), ("-tags", Arity::Word)],
    pos: Pos::Operands,
    harness: None,
    lints: false,
};

const MAKE: Spec = Spec {
    flags: &[
        ("-k", Arity::Bool),
        ("-s", Arity::Bool),
        ("-n", Arity::Bool),
        ("--keep-going", Arity::Bool),
        ("--silent", Arity::Bool),
        ("--quiet", Arity::Bool),
        ("--dry-run", Arity::Bool),
        ("-j", Arity::Num),
        ("--jobs", Arity::Num),
    ],
    pos: Pos::Targets(&["test", "check"]),
    harness: None,
    lints: false,
};

const MVN: Spec = Spec {
    flags: &[
        ("-q", Arity::Bool),
        ("-B", Arity::Bool),
        ("-o", Arity::Bool),
        ("-e", Arity::Bool),
        ("--quiet", Arity::Bool),
        ("--batch-mode", Arity::Bool),
        ("--offline", Arity::Bool),
        ("--errors", Arity::Bool),
        ("--no-transfer-progress", Arity::Bool),
        ("-Dtest", Arity::Word),
    ],
    pos: Pos::Targets(&["test"]),
    harness: None,
    lints: false,
};

const GRADLE: Spec = Spec {
    flags: &[
        ("-q", Arity::Bool),
        ("-i", Arity::Bool),
        ("--quiet", Arity::Bool),
        ("--info", Arity::Bool),
        ("--warn", Arity::Bool),
        ("--offline", Arity::Bool),
        ("--no-daemon", Arity::Bool),
        ("--stacktrace", Arity::Bool),
        ("--rerun-tasks", Arity::Bool),
        ("--continue", Arity::Bool),
        ("--parallel", Arity::Bool),
        ("--console", Arity::Word),
        ("--tests", Arity::Word),
        ("--max-workers", Arity::Num),
    ],
    pos: Pos::Targets(&["test"]),
    harness: None,
    lints: false,
};

const DOTNET: Spec = Spec {
    flags: &[
        ("--no-build", Arity::Bool),
        ("--no-restore", Arity::Bool),
        ("--nologo", Arity::Bool),
        ("-c", Arity::Word),
        ("--configuration", Arity::Word),
        ("-v", Arity::Word),
        ("--verbosity", Arity::Word),
        ("-f", Arity::Word),
        ("--framework", Arity::Word),
        ("--filter", Arity::Word),
    ],
    pos: Pos::Operands,
    harness: None,
    lints: false,
};

const SWIFT: Spec = Spec {
    flags: &[
        ("--parallel", Arity::Bool),
        ("--skip-build", Arity::Bool),
        ("--enable-code-coverage", Arity::Bool),
        ("--verbose", Arity::Bool),
        ("-v", Arity::Bool),
        ("--filter", Arity::Word),
        ("--skip", Arity::Word),
        ("-c", Arity::Word),
        ("--configuration", Arity::Word),
    ],
    pos: Pos::None,
    harness: None,
    lints: false,
};

const COMMAND_KEYS: &[&str] = &[
    "action",
    "command",
    "cmd",
    "cwd",
    "working_dir",
    "timeout_ms",
    "timeout",
    "timeout_secs",
    "background",
    "tty",
    "combined_output",
    "description",
];

fn runner_for<'a>(tokens: &'a [&'a str]) -> Option<(&'static Spec, &'a [&'a str], &'a str)> {
    let rest = |n: usize| &tokens[n..];
    let head = *tokens.first()?;
    let spec = match tokens {
        ["python" | "python3", "-m", "unittest", ..] => return Some((&UNITTEST, rest(3), head)),
        ["python" | "python3", "-m", "pytest", ..] => return Some((&PYTEST, rest(3), head)),
        ["pytest", ..] => return Some((&PYTEST, rest(1), head)),
        ["npm" | "pnpm" | "yarn", "test", ..] => (&NODE_PM, 2),
        ["bun", "test", ..] => (&BUN_TEST, 2),
        ["go", "test", ..] => (&GO_TEST, 2),
        ["go", "build", ..] => (&GO_BUILD, 2),
        ["go", "vet", ..] => (&GO_VET, 2),
        ["cargo", "test", ..] => (&CARGO_TEST, 2),
        ["cargo", "check" | "build", ..] => (&CARGO_BUILD, 2),
        ["cargo", "clippy", ..] => (&CARGO_CLIPPY, 2),
        ["cargo", "doc", ..] => (&CARGO_DOC, 2),
        ["cargo", "fmt", ..] => (&CARGO_FMT, 2),
        ["cargo", "nextest", "run", ..] => (&NEXTEST, 3),
        ["make", ..] => (&MAKE, 1),
        ["mvn", ..] => (&MVN, 1),
        ["gradle", ..] => (&GRADLE, 1),
        ["dotnet", "test", ..] => (&DOTNET, 2),
        ["swift", "test", ..] => (&SWIFT, 2),
        _ => return None,
    };
    Some((spec.0, rest(spec.1), head))
}

fn word_ok(text: &str) -> bool {
    !text.is_empty()
        && text.chars().all(|ch| {
            ch.is_ascii_alphanumeric()
                || matches!(
                    ch,
                    '_' | '.' | ':' | ',' | '/' | '=' | '+' | '@' | '%' | '-'
                )
        })
}

fn is_number(text: &str) -> bool {
    (1..=5).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn lookup(flags: Flags, name: &str) -> Option<Arity> {
    flags
        .iter()
        .find(|(candidate, _)| *candidate == name)
        .map(|(_, arity)| *arity)
}

struct Places<'a> {
    workspace: Option<&'a Path>,
    base: Option<PathBuf>,
}

impl Places<'_> {
    fn inside(&self, raw: &str) -> bool {
        let (Some(workspace), Some(base)) = (self.workspace, self.base.as_deref()) else {
            return false;
        };
        path_inside_workspace(workspace, base, raw)
    }
}

/// The two folders a path with `..` can name when it goes through a link: the
/// one a shell reaches by dropping names, and the one the system reaches by
/// following the link first.
fn readings(path: &Path) -> Vec<PathBuf> {
    let lexical = normalize_path(path);
    let mut physical = PathBuf::new();
    for part in path.components() {
        if part == Component::ParentDir {
            if let Ok(real) = physical.canonicalize() {
                physical = real;
            }
            physical.pop();
        } else {
            physical.push(part);
        }
    }
    let same = lexical == physical
        || matches!(
            (resolve_deepest_existing(&lexical), resolve_deepest_existing(&physical)),
            (Some(a), Some(b)) if a == b
        );
    if same {
        vec![lexical]
    } else {
        vec![lexical, physical]
    }
}

fn path_inside_workspace(workspace: &Path, base: &Path, raw: &str) -> bool {
    let path = Path::new(raw);
    if cfg!(windows)
        && path.components().any(
            |part| matches!(part, Component::Normal(name) if name.to_string_lossy().contains(':')),
        )
    {
        return false;
    }
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    };
    let Ok(root) = workspace.canonicalize() else {
        return false;
    };
    let readings = readings(&joined);
    (readings[0].starts_with(normalize_path(workspace)) || readings[0].starts_with(&root))
        && readings.iter().all(|path| resolves_inside(&root, path))
}

fn resolves_inside(root: &Path, path: &Path) -> bool {
    let mut probe = path;
    loop {
        if let Ok(real) = probe.canonicalize() {
            return real.starts_with(root);
        }
        match std::fs::symlink_metadata(probe) {
            Ok(metadata) if metadata.file_type().is_symlink() => return false,
            Ok(_) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) => {}
            Err(_) => return false,
        }
        match probe.parent() {
            Some(parent) => probe = parent,
            None => return false,
        }
    }
}

fn operand_ok(token: &str, places: &Places<'_>) -> bool {
    word_ok(token) && !token.starts_with('-') && !token.contains('=') && places.inside(token)
}

fn value_ok(arity: Arity, value: &str, places: &Places<'_>) -> bool {
    if !word_ok(value) || value.starts_with('-') {
        return false;
    }
    match arity {
        Arity::Bool => false,
        Arity::Word => true,
        Arity::Num => is_number(value),
        Arity::Path => places.inside(value),
    }
}

fn args_ok(spec: &Spec, args: &[&str], places: &Places<'_>) -> bool {
    let mut targets = 0usize;
    let mut index = 0usize;
    while index < args.len() {
        let token = args[index];
        index += 1;
        if token == "--" {
            return match spec.harness {
                Some(harness) => {
                    targets_ok(spec, targets) && args_ok(harness, &args[index..], places)
                }
                None => false,
            };
        }
        if spec.lints
            && token.len() >= 2
            && matches!(token.get(..2), Some("-D" | "-W" | "-A" | "-F"))
        {
            let value = if token.len() == 2 {
                let Some(next) = args.get(index) else {
                    return false;
                };
                index += 1;
                next
            } else {
                &token[2..]
            };
            if !word_ok(value) || value.contains('=') || value.starts_with('-') {
                return false;
            }
            continue;
        }
        if token.len() > 1 && token.starts_with('-') {
            let (name, inline) = match token.split_once('=') {
                Some((name, value)) => (name, Some(value)),
                None => (token, None),
            };
            let Some(arity) = lookup(spec.flags, name) else {
                if !token.starts_with("--")
                    && token.len() > 2
                    && let Some(short) = token.get(..2)
                    && matches!(lookup(spec.flags, short), Some(Arity::Num))
                    && is_number(&token[2..])
                {
                    continue;
                }
                return false;
            };
            match arity {
                Arity::Bool => {
                    if inline.is_some() {
                        return false;
                    }
                }
                _ => {
                    let value = match inline {
                        Some(value) => value,
                        None => {
                            let Some(next) = args.get(index) else {
                                return false;
                            };
                            index += 1;
                            next
                        }
                    };
                    if !value_ok(arity, value, places) {
                        return false;
                    }
                }
            }
            continue;
        }
        match spec.pos {
            Pos::None => return false,
            Pos::Operands => {
                if !operand_ok(token, places) {
                    return false;
                }
            }
            Pos::Targets(allowed) => {
                if !allowed.contains(&token) {
                    return false;
                }
                targets += 1;
            }
        }
    }
    targets_ok(spec, targets)
}

fn targets_ok(spec: &Spec, targets: usize) -> bool {
    match spec.pos {
        Pos::Targets(_) => targets == 1,
        _ => true,
    }
}

fn redirect_token(token: &str) -> bool {
    matches!(token, "2>&1" | "2>/dev/null" | ">/dev/null")
}

fn trailing_filter_ok(text: &str) -> bool {
    let tokens = text.split_whitespace().collect::<Vec<_>>();
    match tokens.as_slice() {
        ["head" | "tail", "-n", count] => is_number(count),
        ["grep", literal] => word_ok(literal) && !literal.starts_with('-'),
        _ => false,
    }
}

fn command_text(params: &Value) -> Option<&str> {
    params
        .get("command")
        .or_else(|| params.get("cmd"))
        .and_then(Value::as_str)
}

pub(super) fn shell_params_are_routine_runner(params: &Value, workspace: Option<&Path>) -> bool {
    let Some(object) = params.as_object() else {
        return false;
    };
    if object
        .keys()
        .any(|key| !COMMAND_KEYS.contains(&key.as_str()))
    {
        return false;
    }
    if object
        .get("action")
        .is_some_and(|action| action.as_str() != Some("run"))
    {
        return false;
    }
    let Some(command) = command_text(params) else {
        return false;
    };
    if command.len() > 1024
        || !command.chars().all(|ch| {
            ch == ' '
                || ch.is_ascii_alphanumeric()
                || matches!(
                    ch,
                    '_' | '.' | ':' | ',' | '/' | '=' | '+' | '@' | '%' | '-' | '|' | '>' | '&'
                )
        })
    {
        return false;
    }

    if cfg!(windows)
        && !command
            .split('|')
            .all(|part| windows_words_stay_local(part, true))
    {
        return false;
    }

    let mut parts = command.split('|');
    let runner_text = parts.next().unwrap_or_default();
    if let Some(filter) = parts.next()
        && (parts.next().is_some() || !trailing_filter_ok(filter))
    {
        return false;
    }
    let mut tokens = runner_text.split_whitespace().collect::<Vec<_>>();
    let mut redirects = 0;
    while tokens.last().is_some_and(|token| redirect_token(token)) {
        tokens.pop();
        redirects += 1;
    }
    if redirects > 2 {
        return false;
    }

    let Some((spec, args, head)) = runner_for(&tokens) else {
        return false;
    };

    let expansion = codewhale_execpolicy::shell_expand::expand_command(command);
    if expansion.dynamic
        || expansion.nested
        || expansion.arguments_dynamic
        || expansion.commands.is_empty()
        || !expansion.commands.iter().all(|line| {
            line.split_whitespace()
                .next()
                .is_some_and(|first| first == head || matches!(first, "head" | "tail" | "grep"))
        })
    {
        return false;
    }

    let Some(base) = initial_directory(object, workspace) else {
        return false;
    };
    args_ok(spec, args, &Places { workspace, base })
}

/// The directory the call starts in: the workspace, or a `cwd` that stays
/// inside it without a link. `None` when the call names any other directory.
fn initial_directory(
    params: &serde_json::Map<String, Value>,
    workspace: Option<&Path>,
) -> Option<Option<PathBuf>> {
    let Some(directory) = ["cwd", "working_dir"]
        .into_iter()
        .find_map(|key| params.get(key).filter(|value| !value.is_null()))
    else {
        return Some(workspace.map(Path::to_path_buf));
    };
    let workspace = workspace?;
    let start = directory_inside_workspace(workspace, workspace, directory.as_str()?)?;
    let root = workspace.canonicalize().ok()?;
    let below = start
        .strip_prefix(normalize_path(workspace))
        .or_else(|_| start.strip_prefix(&root))
        .ok()?;
    let mut folder = root.clone();
    let through_a_link = below.components().any(|part| {
        folder.push(part);
        folder
            .symlink_metadata()
            .is_ok_and(|entry| entry.file_type().is_symlink())
    });
    (!through_a_link && start.is_dir()).then_some(Some(start))
}

/// `None` as well when the path goes back up through a link, because shells
/// and the system then disagree about where it leads.
fn directory_inside_workspace(workspace: &Path, base: &Path, raw: &str) -> Option<PathBuf> {
    (!raw.is_empty()
        && !raw.contains(['\0', '~', '$', '*', '?', '[', ']', '{', '}'])
        && path_inside_workspace(workspace, base, raw))
    .then(|| readings(&base.join(raw)))
    .filter(|folders| folders.len() == 1)
    .and_then(|mut folders| folders.pop())
}

pub(super) fn shell_params_are_routine(
    params: &Value,
    workspace: Option<&Path>,
    is_protected: &dyn Fn(&Path) -> bool,
) -> bool {
    let Some(command) = super::shell_command_param(params) else {
        return false;
    };
    if !codewhale_sandbox::shell_dispatcher::global_dispatcher()
        .kind()
        .splits_as_judged(command)
        || command_discards_work(command)
        || super::shell_command_is_non_routine_for_auto_review(command)
    {
        return false;
    }
    if shell_params_are_routine_runner(params, workspace) {
        return true;
    }

    // The command-safety analyzer reasons about one argv-shaped command. Do
    // not let shell composition hide an unsafe second stage or redirect a
    // routine command into a sensitive target. `&&`, `||`, and `;` are split
    // and checked below; pipelines, backgrounding, redirection, and command
    // substitution remain approval-gated in Auto-Review.
    let command_without_boolean_operators = command.replace("&&", "").replace("||", "");
    if command_without_boolean_operators
        .chars()
        .any(|ch| matches!(ch, '|' | '&' | '>' | '<' | '`'))
        || command.contains("$(")
    {
        return false;
    }

    // The segments below are trimmed; the shell keeps unusual spaces as text.
    let trimmed_differently = command.split(['\n', ';', '&', '|']).any(|segment| {
        segment.trim() != codewhale_execpolicy::command_safety::trim_shell_blanks(segment)
    });
    !trimmed_differently
        && segments_are_on_the_floor(
            &super::split_shell_segments_for_review(command),
            params,
            workspace,
            is_protected,
        )
}

/// Every segment is recognized from its full argument list, and every write
/// lands inside the workspace, and on nothing protected, from each directory
/// the line may be in by then.
fn segments_are_on_the_floor(
    segments: &[String],
    params: &Value,
    workspace: Option<&Path>,
    is_protected: &dyn Fn(&Path) -> bool,
) -> bool {
    let mut directories = params
        .as_object()
        .and_then(|object| initial_directory(object, workspace))
        .flatten()
        .map(|directory| vec![directory]);
    let mut entries_may_have_moved = false;
    let mut repository_may_have_changed = false;
    !segments.is_empty()
        && segments.iter().all(|segment| {
            if super::shell_segment_is_exact_readonly_git_probe(segment) {
                return true;
            }
            if !matches!(
                analyze_command(segment).level,
                SafetyLevel::Safe | SafetyLevel::WorkspaceSafe
            ) {
                return false;
            }
            let Some(words) = platform_command_words(segment) else {
                return false;
            };
            let verb = words.first().map(String::as_str);
            let command = floor_command(segment);
            if (repository_may_have_changed && verb == Some("git"))
                || (entries_may_have_moved && !matches!(command, Some(FloorCommand::Read)))
            {
                return false;
            }
            match command {
                None => false,
                Some(FloorCommand::Read) => true,
                Some(FloorCommand::ChangeDirectory(target)) => {
                    directories = directories.take().and_then(|mut known| {
                        let moved = known
                            .iter()
                            .map(|base| directory_inside_workspace(workspace?, base, &target))
                            .collect::<Option<Vec<_>>>()?;
                        for folder in moved {
                            if !known.contains(&folder) {
                                known.push(folder);
                            }
                        }
                        (known.len() <= 16).then_some(known)
                    });
                    true
                }
                Some(FloorCommand::WorkspaceWrite(mut paths)) => {
                    let made_folders = repository_may_have_changed;
                    entries_may_have_moved |= !matches!(verb, Some("mkdir" | "touch"));
                    repository_may_have_changed |= verb != Some("touch");
                    if verb == Some("git")
                        && !directories
                            .as_ref()
                            .is_some_and(|known| known.iter().all(|base| in_a_checkout(base)))
                    {
                        return false;
                    }
                    if let Some(verb @ ("cp" | "mv")) = verb {
                        let bases = directories.as_deref().unwrap_or_default();
                        if verb == "cp" && copy_may_merge_folders(bases, &words[1..], made_folders)
                        {
                            return false;
                        }
                        paths.extend(copied_entries(verb, &words[1..]));
                    }
                    directories.as_ref().is_some_and(|known| {
                        workspace.is_some_and(|workspace| {
                            known.iter().all(|base| {
                                paths.iter().all(|path| {
                                    path_inside_workspace(workspace, base, path)
                                        && !is_protected(&base.join(path))
                                })
                            })
                        })
                    })
                }
            }
        })
}

/// Whether Git finds the repository through a `.git` entry, not through files
/// of the project that are laid out as a repository.
fn in_a_checkout(directory: &Path) -> bool {
    let present = |path: PathBuf| path.symlink_metadata().is_ok();
    directory.canonicalize().is_ok_and(|directory| {
        directory
            .ancestors()
            .find(|ancestor| present(ancestor.join(".git")) || present(ancestor.join("HEAD")))
            .is_none_or(|ancestor| ancestor.join(".git").exists())
    })
}

fn short_target(arg: &str) -> bool {
    arg.starts_with('-') && arg.contains('t')
}

/// Whether a copy can write through a link: a recursive one into a folder that
/// is already there, or any copy that writes the same destination twice.
/// `made_folders` says that an earlier command in the line made folders.
fn copy_may_merge_folders(bases: &[PathBuf], args: &[String], made_folders: bool) -> bool {
    let short = |flag: char| {
        args.iter().any(|arg| {
            arg.strip_prefix('-')
                .filter(|rest| !rest.starts_with('-'))
                .is_some_and(|rest| rest.split('t').next().unwrap_or_default().contains(flag))
        })
    };
    let long = |name: &str| args.iter().any(|arg| arg == name);
    let recursive =
        ['r', 'R', 'a'].into_iter().any(short) || long("--recursive") || long("--archive");
    let entries = copied_entries("cp", args);
    let mut names = entries
        .iter()
        .map(|entry| entry.to_lowercase())
        .collect::<Vec<_>>();
    names.sort_unstable();
    names.dedup();
    if names.len() != entries.len()
        || (entries.len() > 1 && entries.iter().any(|entry| !entry.is_ascii()))
    {
        return true;
    }
    if !recursive {
        return false;
    }
    let mut options = true;
    let paths = args
        .iter()
        .filter(|arg| {
            let ends_options = options && *arg == "--";
            options &= !ends_options;
            !ends_options && (!options || !arg.starts_with('-'))
        })
        .collect::<Vec<_>>();
    let names_target = args
        .iter()
        .any(|arg| arg.starts_with("--t") || (!arg.starts_with("--") && short_target(arg)));
    let sources = match paths.split_last() {
        Some((_, sources)) if !names_target => sources,
        _ => &paths[..],
    };
    let copies_contents = short('T')
        || long("--no-target-directory")
        || sources
            .iter()
            .any(|path| path.ends_with(['/', '\\']) || path.ends_with('.'));
    if made_folders && copies_contents && sources.len() > 1 {
        return true;
    }
    let exists = |base: &PathBuf, path: &str| base.join(path).symlink_metadata().is_ok();
    bases.iter().any(|base| {
        entries.iter().any(|entry| exists(base, entry))
            || (copies_contents
                && entries.iter().any(|entry| {
                    entry
                        .rsplit_once('/')
                        .is_some_and(|(directory, _)| exists(base, directory))
                }))
            || (entries.is_empty() && !paths.is_empty())
    })
}

fn git_discards(argv: &[&str]) -> bool {
    let Some(at) = argv
        .iter()
        .skip(1)
        .position(|word| matches!(*word, "checkout" | "restore" | "switch"))
        .map(|at| at + 1)
    else {
        return false;
    };
    if at != 1 {
        return true;
    }
    let rest = &argv[2..];
    let plain = |word: &str| word_ok(word) && !word.starts_with('-');
    match argv[1] {
        "restore" => true,
        "checkout" => {
            !matches!(rest, [flag @ ("-b" | "-B"), name] | [flag @ ("-b" | "-B"), name, _]
            if plain(name) && (rest.len() == 2 || plain(rest[2])) && !flag.is_empty())
        }
        _ => rest.iter().any(|word| {
            matches!(*word, "--force" | "--discard-changes" | "--force-create")
                || (word.starts_with('-')
                    && !word.starts_with("--")
                    && word.chars().skip(1).any(|ch| matches!(ch, 'f' | 'C')))
        }),
    }
}

fn is_env_assignment(token: &str) -> bool {
    let Some((name, _)) = token.split_once('=') else {
        return false;
    };
    !name.is_empty()
        && name
            .chars()
            .next()
            .is_some_and(|ch| ch == '_' || ch.is_ascii_alphabetic())
        && name
            .chars()
            .all(|ch| ch == '_' || ch.is_ascii_alphanumeric())
}

fn normalized_command_word(token: &str) -> String {
    let normalized = token.trim_matches(['"', '\'']).replace('\\', "/");
    let base = normalized.rsplit('/').next().unwrap_or(&normalized);
    base.strip_suffix(".exe")
        .unwrap_or(base)
        .to_ascii_lowercase()
}

fn strip_env_prefix(tokens: &[String]) -> &[String] {
    let mut index = 0usize;
    while index < tokens.len() {
        let token = tokens[index].as_str();
        if normalized_command_word(token) == "env" {
            index += 1;
            while index < tokens.len()
                && (tokens[index].starts_with('-') || is_env_assignment(&tokens[index]))
            {
                index += 1;
            }
            continue;
        }
        if is_env_assignment(token) {
            index += 1;
            continue;
        }
        break;
    }
    &tokens[index..]
}

fn argv_readings(segment: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    if let Some(words) = shlex::split(segment) {
        out.push(words);
    } else {
        out.push(
            segment
                .split_whitespace()
                .map(|word| word.replace(['"', '\''], ""))
                .filter(|word| !word.is_empty())
                .collect(),
        );
    }
    let expansion = codewhale_execpolicy::shell_expand::expand_command(segment);
    out.extend(expansion.words);
    out
}

pub(super) fn command_discards_work(command: &str) -> bool {
    let expansion = codewhale_execpolicy::shell_expand::expand_command(command);
    if expansion.words.iter().any(|words| {
        words
            .split(|word| matches!(word.as_str(), ";" | "&" | "&&" | "|" | "||"))
            .any(|segment| {
                let slice = strip_env_prefix(segment);
                let refs = slice.iter().map(String::as_str).collect::<Vec<_>>();
                refs.first()
                    .is_some_and(|first| normalized_command_word(first) == "git")
                    && git_discards(&refs)
            })
    }) {
        return true;
    }
    let mut lines = expansion
        .commands
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>();
    lines.push(command);
    lines.into_iter().any(|line| {
        line.split(['\n', ';', '&', '|']).any(|segment| {
            argv_readings(segment).into_iter().any(|words| {
                let slice = strip_env_prefix(&words);
                let refs = slice.iter().map(String::as_str).collect::<Vec<_>>();
                refs.first()
                    .is_some_and(|first| normalized_command_word(first) == "git")
                    && git_discards(&refs)
            })
        })
    })
}

#[cfg(test)]
mod tests {
    use super::super::{AutoReviewAction, AutoReviewContext, AutoReviewPolicy, RunOrigin};
    use codewhale_execpolicy::ApprovalMode;
    use serde_json::{Value, json};

    fn decide(params: &Value, workspace: &std::path::Path, mode: ApprovalMode) -> AutoReviewAction {
        let ctx = AutoReviewContext::from_tool_call(
            "exec_shell",
            params,
            RunOrigin::Interactive,
            mode,
            true,
            Some(workspace),
        );
        AutoReviewPolicy::default().evaluate(&ctx).action
    }

    fn routine(command: &str, workspace: &std::path::Path) -> bool {
        super::shell_params_are_routine_runner(&json!({ "command": command }), Some(workspace))
    }

    fn auto_allows(params: Value, workspace: &std::path::Path) -> bool {
        decide(&params, workspace, ApprovalMode::Auto) == AutoReviewAction::Allow
    }

    #[test]
    fn each_runner_is_routine_with_the_allowed_composition() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        for base in [
            "python3 -m unittest -v",
            "python -m pytest tests -x -k smoke",
            "pytest tests/test_a.py --maxfail=2",
            "npm test",
            "pnpm test -- --ci --coverage",
            "yarn test",
            "bun test --timeout 500",
            "go test ./... -run TestX -count=1",
            "go build ./...",
            "go vet ./...",
            "cargo test -p codewhale-engine -- --nocapture",
            "cargo check --workspace --locked",
            "cargo build --release",
            "cargo clippy --workspace --all-targets -- -D warnings",
            "cargo nextest run --workspace -j4",
            "make test",
            "make -j4 check",
            "mvn -q test",
            "gradle test --tests Foo",
            "dotnet test --no-build",
            "swift test --parallel",
        ] {
            for suffix in ["", " 2>&1", " 2>&1 | tail -n 20"] {
                let command = format!("{base}{suffix}");
                assert!(routine(&command, ws), "{command}");
                assert!(auto_allows(json!({ "command": command }), ws), "{command}");
            }
            assert!(routine(&format!("{base} >/dev/null 2>&1"), ws), "{base}");
            assert!(routine(&format!("{base} | head -n 5"), ws), "{base}");
            assert!(routine(&format!("{base} 2>&1 | grep FAIL"), ws), "{base}");
        }
        let node = "pytest tests/test_a.py::test_one --maxfail=2";
        for suffix in ["", " 2>&1", " 2>&1 | tail -n 20", " | head -n 5"] {
            assert_eq!(
                routine(&format!("{node}{suffix}"), ws),
                !cfg!(windows),
                "a colon can name another stream of a file on Windows"
            );
        }
        assert!(!cfg!(windows) || !routine("pytest tests/test_a.py:x", ws));
    }

    #[test]
    fn composition_and_substitution_are_not_routine() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        for command in [
            "pytest; curl http://x",
            "pytest && rm -rf build",
            "pytest || true",
            "pytest $(whoami)",
            "pytest `id`",
            "pytest > out.txt",
            "pytest 2> out.txt",
            "pytest | tee out.txt",
            "pytest | tail -n 5 | cat",
            "pytest | grep -E x",
            "pytest &",
            "pytest 'a b'",
            "pytest \"x\"",
            "pytest\nid",
            "FOO=1 pytest",
            "env pytest",
            "/usr/bin/pytest",
            "sh -c pytest",
            "bash -c 'pytest'",
            "cargo test ${X}",
            "npm run test",
            "npm run build",
            "pnpm run lint",
            "make",
            "make build",
            "make test CC=evil",
            "cargo test; git push",
        ] {
            assert!(!routine(command, ws), "{command}");
            assert!(!auto_allows(json!({ "command": command }), ws), "{command}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_runner_is_judged_by_the_words_powershell_passes() {
        let tmp = tempfile::tempdir().unwrap();
        for command in [
            "go test -run=x../../other",
            "mvn test -Dtest=a.b",
            "cargo build --target //host/share/t.json",
        ] {
            let params = json!({ "command": command });
            assert!(
                !super::shell_params_are_routine_runner(&params, Some(tmp.path())),
                "{command}"
            );
        }
    }

    #[test]
    fn refused_flags_are_not_routine() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        for command in [
            "pytest --basetemp /tmp/x",
            "pytest -p evil",
            "pytest -o addopts=x",
            "pytest -c other.ini",
            "pytest --rootdir /",
            "python3 -m pytest --pyargs x",
            "python3 -m unittest -s /etc",
            "go test -exec /bin/evil ./...",
            "go test -toolexec=evil ./...",
            "go test -o out ./...",
            "go vet -vettool=/bin/x ./...",
            "npm test --prefix /tmp",
            "npm test --script-shell /bin/sh",
            "npm test -- --config evil.js",
            "pnpm test --dir /tmp",
            "yarn test --cwd /tmp",
            "bun test --preload ./x.ts",
            "gradle test --init-script x.gradle",
            "gradle test -p /tmp",
            "gradle test -I x",
            "make -C /tmp test",
            "make -f /tmp/Makefile test",
            "make --eval=x test",
            "cargo --config build.rustc=evil test",
            "cargo test --config build.rustc=evil",
            "cargo test --target-dir /tmp/x",
            "cargo test --manifest-path /etc/Cargo.toml",
            "cargo test --manifest-path ../Cargo.toml",
            "cargo +nightly test",
            "cargo nextest run --config-file x.toml",
            "cargo clippy --fix",
            "mvn test -s settings.xml",
            "mvn test -Dexec.mainClass=x",
            "dotnet test --settings x.runsettings",
            "dotnet test --logger x",
            "swift test --package-path /tmp",
            "swift test -Xswiftc -x",
        ] {
            assert!(!routine(command, ws), "{command}");
        }
    }

    #[test]
    fn paths_outside_the_workspace_are_not_routine() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        std::fs::create_dir(ws.join("sub")).unwrap();
        assert!(routine("pytest sub", ws));
        for command in [
            "pytest /etc",
            "pytest ../other",
            "pytest sub/../../other",
            "go test ../...",
            "cargo test --manifest-path /tmp/Cargo.toml",
        ] {
            assert!(!routine(command, ws), "{command}");
        }
        let outside = tempfile::tempdir().unwrap();
        let params = json!({ "command": "pytest", "cwd": outside.path().to_str().unwrap() });
        assert!(!super::shell_params_are_routine_runner(&params, Some(ws)));
        assert!(!super::shell_params_are_routine_runner(
            &json!({ "command": "pytest", "cwd": ".." }),
            Some(ws)
        ));
        assert!(super::shell_params_are_routine_runner(
            &json!({ "command": "pytest", "cwd": "sub" }),
            Some(ws)
        ));
        for extra in [
            json!({ "command": "pytest", "env": { "PYTEST_ADDOPTS": "-p evil" } }),
            json!({ "command": "pytest", "stdin": "x" }),
            json!({ "command": "pytest", "sandbox_permissions": "workspace-write" }),
            json!({ "command": "pytest", "action": "interact" }),
        ] {
            assert!(
                !super::shell_params_are_routine_runner(&extra, Some(ws)),
                "{extra}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_out_of_the_workspace_is_not_routine() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("link")).unwrap();
        assert!(!routine("pytest link", dir.path()));
        assert!(!routine("pytest link/new", dir.path()));
    }

    #[test]
    fn discard_forms_are_never_routine_in_auto_review() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        for command in [
            "git restore .",
            "git restore src/a.rs",
            "git restore --staged x",
            "git checkout -- .",
            "git checkout -- src/a.rs",
            "git checkout HEAD src/a.rs",
            "git checkout -f",
            "git checkout main",
            "git checkout src/a.rs",
            "git switch -f main",
            "git switch --discard-changes main",
            "git switch --force main",
            "git -C . checkout -f",
            "git 'restore' .",
            "/usr/bin/git restore .",
            "git status && git restore .",
        ] {
            assert!(!auto_allows(json!({ "command": command }), ws), "{command}");
        }
        for command in [
            "git switch main",
            "git switch -c feature-x",
            "git checkout -b feature-x",
            "git checkout -B feature-x",
            "git switch -c feat/new-branch",
            "git checkout -b feat/new-branch",
            "git reset --soft HEAD~1",
        ] {
            assert!(auto_allows(json!({ "command": command }), ws), "{command}");
        }
    }

    #[test]
    fn ask_and_accept_edits_are_unchanged_for_the_same_commands() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        for command in [
            "pytest",
            "cargo test --config x",
            "git restore .",
            "python3 -m unittest 2>&1",
        ] {
            for mode in [ApprovalMode::Suggest, ApprovalMode::Never] {
                let params = json!({ "command": command });
                let ctx = AutoReviewContext::from_tool_call(
                    "exec_shell",
                    &params,
                    RunOrigin::Interactive,
                    mode,
                    true,
                    Some(ws),
                );
                assert_ne!(
                    AutoReviewPolicy::default().evaluate(&ctx).reason,
                    "Auto-Review allows a proven read/build/test shell command",
                    "{command}"
                );
            }
        }
    }

    #[test]
    fn unproven_shell_hold_names_the_routine_list() {
        let dir = tempfile::tempdir().unwrap();
        let params = json!({ "command": "python3 -m unittest && curl x.test" });
        let ctx = AutoReviewContext::from_tool_call(
            "exec_shell",
            &params,
            RunOrigin::Interactive,
            ApprovalMode::Auto,
            true,
            Some(dir.path()),
        );
        let decision = AutoReviewPolicy::default().evaluate(&ctx);
        assert_eq!(decision.action, AutoReviewAction::AskUser);
        assert!(
            decision.reason.contains("routine list"),
            "{}",
            decision.reason
        );
    }

    #[test]
    fn disguised_runner_or_discard_forms_do_not_bypass_review() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        for command in [
            r#"cargo "test" --manifest-path /etc/Cargo.toml"#,
            r#""cargo" test --config build.rustc=evil"#,
            r#"cargo 'build' --target-dir /tmp/x"#,
            r#"'make' -f /tmp/evil.mk test"#,
            r#""/usr/bin/make" -f /tmp/evil.mk"#,
            r#""/usr/bin/cargo" test --target-dir /tmp/x"#,
            "FOO=1 make -f /tmp/evil.mk",
            "env cargo test --target-dir /tmp/x",
            r#""git" "restore" ."#,
            "FOO=1 git restore .",
            "env git checkout -- .",
        ] {
            assert!(!auto_allows(json!({ "command": command }), ws), "{command}");
        }
    }

    #[test]
    fn commands_that_run_repository_code_or_programs_go_to_the_reviewer() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        for command in [
            "git rebase --exec 'touch x' HEAD~1",
            "git rebase -qx 'touch x' HEAD~1",
            "git rebase --exe 'touch x' HEAD~1",
            "git status && git rebase -x 'touch x' HEAD~1",
            "pip install ./x",
            "pip install x",
            "npm install",
            "npm ci",
            "npm update",
            "cmake -P x.cmake",
            "cmake -B build -S .",
            "ninja",
            "git diff --ext-diff HEAD",
            "git show --ext-diff HEAD",
            "git log -p --ext-diff -1",
            "git diff --textconv HEAD",
            "git log --show-signature -1",
            "file --compile magic",
            "file -bC magic",
            "cargo doc --config x.toml",
            "cargo fmt -- --config-path /tmp",
            "./cp a b",
            "LD_PRELOAD=./x.so cp a b",
        ] {
            assert!(!auto_allows(json!({ "command": command }), ws), "{command}");
        }
        for command in [
            "ls",
            "git status",
            "git diff HEAD",
            "git diff --stat HEAD",
            "git log -1",
            "git show HEAD",
            "git merge --no-ff topic",
            "git rebase main",
            "cargo doc --no-deps",
            "cargo fmt --all",
            "cargo fmt --all -- --check",
            "mkdir -p src/a",
            "cp a.txt b.txt",
            "cd src && git status && rg -n foo",
        ] {
            assert!(auto_allows(json!({ "command": command }), ws), "{command}");
        }
    }

    #[test]
    fn writes_follow_the_directory_they_run_in() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().canonicalize().unwrap();
        let full_name = real.to_string_lossy();
        let ws = std::path::Path::new(full_name.trim_start_matches(r"\\?\"));
        std::fs::create_dir(ws.join("sub")).unwrap();
        let inside = ws.join("sub").to_string_lossy().into_owned();
        for command in [
            "cd sub && touch a".to_string(),
            "cd sub; cp a b".to_string(),
        ] {
            assert!(auto_allows(json!({ "command": command }), ws), "{command}");
        }
        assert!(auto_allows(
            json!({ "command": "touch a", "cwd": inside }),
            ws
        ));
        for command in [
            "cd /tmp && touch a",
            "cd .. && cp a b",
            "cd && touch a",
            "cd ~ && touch a",
            "cd $X && touch a",
            "cd /tmp; cd sub; git merge topic",
        ] {
            assert!(!auto_allows(json!({ "command": command }), ws), "{command}");
        }
        assert!(!auto_allows(
            json!({ "command": "touch a", "cwd": "/tmp" }),
            ws
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_write_through_a_symlink_out_of_the_workspace_goes_to_the_reviewer() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("link")).unwrap();
        for command in ["cp a link", "cp -vtlink a", "touch link/a"] {
            assert!(
                !auto_allows(json!({ "command": command }), dir.path()),
                "{command}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_copy_onto_a_link_inside_the_destination_goes_to_the_reviewer() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let ws = dir.path();
        std::fs::create_dir_all(ws.join("out")).unwrap();
        std::fs::create_dir_all(ws.join("src")).unwrap();
        std::fs::write(outside.path().join("real"), "x").unwrap();
        for name in ["a", "b", "plain"] {
            std::fs::write(ws.join("src").join(name), "x").unwrap();
        }
        symlink(outside.path().join("real"), ws.join("out/a")).unwrap();
        symlink(outside.path().join("missing"), ws.join("out/b")).unwrap();
        for command in [
            "cp src/a out",
            "cp src/plain src/a out/",
            "cp -t out src/a",
            "cp -vtout src/a",
            "mv src/a out",
            "mv --target-directory=out src/a",
            "cp src/b out",
        ] {
            assert!(!auto_allows(json!({ "command": command }), ws), "{command}");
        }
        for command in ["cp src/plain out", "cp -t out src/plain", "cp src/a src/c"] {
            assert!(auto_allows(json!({ "command": command }), ws), "{command}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_recursive_copy_onto_an_existing_folder_goes_to_the_reviewer() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let ws = dir.path();
        std::fs::create_dir_all(ws.join("out/src")).unwrap();
        std::fs::create_dir_all(ws.join("src")).unwrap();
        std::fs::create_dir_all(ws.join("lib/src")).unwrap();
        std::fs::write(outside.path().join("real"), "x").unwrap();
        symlink(outside.path().join("real"), ws.join("out/src/f")).unwrap();
        for command in [
            "cp -r src out",
            "cp -vR src out",
            "cp -a src out/",
            "cp -a src out/.",
            "cp --recursive src out",
            "cp -rt out src",
            "cp -rtout src",
            "cp -rT src out/src",
            "cp -r src/ out/src",
            "cp -r src/. out/src",
            "cp -r . out",
            "cp -r src lib/src new",
            "cp -R -- -src/. lib out",
            "cp -R -- -src/. out/src",
        ] {
            assert!(!auto_allows(json!({ "command": command }), ws), "{command}");
        }
        for command in [
            "cp -r src new",
            "cp -r lib out",
            "cp -r lib out/",
            "cp -rt out lib",
        ] {
            assert!(auto_allows(json!({ "command": command }), ws), "{command}");
        }
    }

    #[test]
    fn a_git_write_in_a_folder_laid_out_as_a_repository_goes_to_the_reviewer() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        std::fs::create_dir_all(ws.join(".git")).unwrap();
        std::fs::create_dir_all(ws.join("sub")).unwrap();
        std::fs::create_dir_all(ws.join("bare")).unwrap();
        std::fs::write(ws.join("bare/HEAD"), "ref: refs/heads/main").unwrap();
        for command in ["git switch topic", "cd sub && git switch topic"] {
            assert!(auto_allows(json!({ "command": command }), ws), "{command}");
        }
        assert!(!auto_allows(
            json!({ "command": "cd bare && git switch topic" }),
            ws
        ));
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            std::fs::create_dir_all(ws.join("dangling")).unwrap();
            symlink("refs/heads/main", ws.join("dangling/HEAD")).unwrap();
            std::fs::create_dir_all(ws.join("bare/refs")).unwrap();
            symlink("bare/refs", ws.join("docs")).unwrap();
            std::fs::create_dir_all(ws.join("bare/out/src")).unwrap();
            symlink("../sub", ws.join("bare/link")).unwrap();
            for command in [
                "cd dangling && git switch topic",
                "cd docs && git switch -c topic",
                "cd bare/link/.. && git switch -c topic",
                "cd bare/link; cd .. && git switch -c topic",
                "cd bare/link/.. && cp -R src out",
                "cd bare/link; cd ..; cp -R src out",
                "cd bare/link/.. && touch x",
            ] {
                assert!(!auto_allows(json!({ "command": command }), ws), "{command}");
            }
            symlink("bare/refs", ws.join("start")).unwrap();
            for command in ["touch x", "cd ../link/.. && touch x"] {
                assert!(
                    !auto_allows(json!({ "command": command, "cwd": "start" }), ws),
                    "{command}"
                );
            }
            assert!(auto_allows(
                json!({ "command": "touch x", "cwd": "sub" }),
                ws
            ));
        }
    }

    #[test]
    fn a_protected_target_is_held_from_every_folder_the_line_may_be_in() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        for folder in [".git/hooks", ".github/workflows", "real", "docs"] {
            std::fs::create_dir_all(ws.join(folder)).unwrap();
        }
        std::fs::write(ws.join("docs/guide.md"), "x").unwrap();
        for command in [
            "cd .github; cd nope; cp evil.yml workflows",
            "cd .github; cd nope; mv evil.yml workflows",
            "cd .github; cd nope; touch workflows/evil.yml",
            "mkdir -p .github/new && cd .github && cd nope; touch workflows/evil.yml",
        ] {
            assert!(!auto_allows(json!({ "command": command }), ws), "{command}");
        }
        for command in [
            "cd docs; cd nope; touch x",
            "cd real/../docs && touch x",
            "mkdir -p n && cd docs/../n && touch x",
        ] {
            assert!(auto_allows(json!({ "command": command }), ws), "{command}");
        }
        let params = json!({ "command": "cd docs; cd nope; touch guide.md" });
        for loaded in [vec![], vec![ws.join("docs/guide.md")]] {
            let ctx = AutoReviewContext::from_tool_call_with_loaded_instructions(
                "exec_shell",
                &params,
                RunOrigin::Interactive,
                ApprovalMode::Auto,
                true,
                Some(ws),
                &loaded,
            );
            let allowed =
                AutoReviewPolicy::default().evaluate(&ctx).action == AutoReviewAction::Allow;
            assert_eq!(allowed, loaded.is_empty());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink("../.git/hooks", ws.join("docs/hk")).unwrap();
            symlink("../.git/hooks", ws.join("real/hk")).unwrap();
            symlink("real", ws.join("l")).unwrap();
            for command in [
                "cd docs; cd nope; cp post-merge hk",
                "cd l && cp post-merge hk",
                "cd l; touch hk/post-merge",
            ] {
                assert!(!auto_allows(json!({ "command": command }), ws), "{command}");
            }
        }
    }

    #[test]
    fn a_write_after_a_move_in_the_same_line_goes_to_the_reviewer() {
        let dir = tempfile::tempdir().unwrap();
        for command in [
            "mv a/l l; cp f l",
            "cp a b && touch c",
            "git switch topic; cp a out",
            "cp a b && git diff",
            "mv a b; ls; git status -sb",
            "git switch topic && git log -1",
            "cp a/l b/l out",
            "cp a/\u{e9} b/e\u{301} out",
            "cp a/s b/\u{17f} out",
            "mv a/l l && cd l && git switch -c x",
            "mv a/l l && cd l && ls",
            "git switch topic && cd sub && git merge x",
            "cp a b && git merge topic",
            "mkdir a/objects a/refs && cd a && git status",
            "mkdir objects refs && git status",
            "mkdir -p out && cp -R a/ c/ out",
            "cp a out\u{a0} && ls",
            "touch a\u{3000}; ls",
        ] {
            assert!(
                !auto_allows(json!({ "command": command }), dir.path()),
                "{command}"
            );
        }
        for command in [
            "mkdir -p out && cp a out",
            "mkdir -p out && cp -R a out/",
            "touch a; mv a b",
            "cp a b; ls",
            "touch a && git diff",
            "mkdir -p a && cd a && touch b",
        ] {
            assert!(
                auto_allows(json!({ "command": command }), dir.path()),
                "{command}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_that_cannot_be_resolved_is_not_inside_the_workspace() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let ws = dir.path();
        symlink(outside.path().join("missing"), ws.join("gone")).unwrap();
        symlink("loop", ws.join("loop")).unwrap();
        std::fs::create_dir(outside.path().join("deep")).unwrap();
        symlink(outside.path().join("deep"), ws.join("away")).unwrap();
        for path in ["gone", "gone/new", "loop", "loop/new", "away/../new"] {
            assert!(!super::path_inside_workspace(ws, ws, path), "{path}");
        }
        assert!(super::path_inside_workspace(ws, ws, "new/deep"));
        assert!(!auto_allows(json!({ "command": "touch gone" }), ws));
    }

    #[test]
    fn commands_that_change_the_shell_for_later_ones_go_to_the_reviewer() {
        let dir = tempfile::tempdir().unwrap();
        for command in [
            "printf -v PATH %s ./x; ls",
            "printf -v GIT_EXTERNAL_DIFF %s x; git diff",
            "printf 'x%n' PATH; ls",
            "set -a; git diff",
            "set PATH=x&& ls",
            "echo ${PATH::=x}; ls",
            "echo $[PATH=1]; ls",
            "cd ${PATH::=x}; ls",
        ] {
            assert!(
                !auto_allows(json!({ "command": command }), dir.path()),
                "{command}"
            );
        }
        for command in ["printf '%s\\n' hi", "printf hi; git diff"] {
            assert!(
                auto_allows(json!({ "command": command }), dir.path()),
                "{command}"
            );
        }
    }

    #[test]
    fn protected_targets_are_held_in_every_option_spelling() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path();
        std::fs::create_dir_all(ws.join(".github/workflows")).unwrap();
        for command in [
            "cp -t .github/workflows a.yml",
            "cp -t.github/workflows a.yml",
            "cp -vt.github/workflows a.yml",
            "cp -vt .github/workflows a.yml",
            "cp -ft.github/workflows a.yml",
            "cp a.yml -vt.github/workflows",
            "cp --target-dir=.github/workflows a.yml",
            "cp --t .github/workflows a.yml",
            "mv -vt.github/workflows a.yml",
            "ln -st.github/workflows a.yml",
            "install -Dt.github/workflows a.yml",
            "cp -vt.cargo x/config.toml",
            "cp x/config.toml .cargo",
            "cp -r x/workflows .github",
            "cp -vtdocs x/AGENTS.md",
            "mv -vtdocs x/AGENTS.md",
            "install -Dtdocs x/AGENTS.md",
            "cp --target-dir=docs x/AGENTS.md",
        ] {
            let params = json!({ "command": command });
            let ctx = AutoReviewContext::from_tool_call(
                "exec_shell",
                &params,
                RunOrigin::Interactive,
                ApprovalMode::Auto,
                true,
                Some(ws),
            );
            let decision = AutoReviewPolicy::default().evaluate(&ctx);
            assert_eq!(decision.action, AutoReviewAction::AskUser, "{command}");
            assert!(
                ctx.protected_path_write || ctx.protected_instruction_write,
                "{command}: {}",
                decision.reason
            );
        }
    }
}
