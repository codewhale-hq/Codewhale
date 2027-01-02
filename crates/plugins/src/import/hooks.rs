use std::collections::BTreeSet;

use codewhale_config::hooks::{HookEvent, ImportedHook};
use regex::{Regex, RegexBuilder};
use serde_json::{Map, Value};

use super::components::contained_path;
use super::variables::{Folder, fill_folders};
use super::{Bundle, RUNS_IN_A_SANDBOX, is_empty_value, quoted};
use crate::manifest::looks_like_literal_credential;

const DEFAULT_FILE: &str = "hooks/hooks.json";
const MAX_HOOKS: usize = 64;
const MAX_COMMAND_CHARS: usize = 8_192;
const MAX_MATCHER_BYTES: usize = 64 * 1024;
const DEFAULT_TIMEOUT_SECS: u64 = 60;
const MAX_TIMEOUT_SECS: u64 = 600;

struct Event {
    name: &'static str,
    fires_on: HookEvent,
}

const EVENTS: &[Event] = &[
    Event::new("PreToolUse", HookEvent::ToolCallBefore),
    Event::new("PostToolUse", HookEvent::ToolCallAfter),
    Event::new("PostToolUseFailure", HookEvent::ToolCallAfter),
    Event::new("SessionStart", HookEvent::MessageSubmit),
    Event::new("UserPromptSubmit", HookEvent::MessageSubmit),
    Event::new("Stop", HookEvent::TurnEnd),
    Event::new("StopFailure", HookEvent::SessionError),
    Event::new("SubagentStart", HookEvent::SubagentSpawn),
    Event::new("SubagentStop", HookEvent::SubagentComplete),
    Event::new("PreCompact", HookEvent::PreCompact),
    Event::new("SessionEnd", HookEvent::SessionEnd),
];

const TOOLS: &[&str] = &[
    "Agent",
    "Bash",
    "Edit",
    "Glob",
    "Grep",
    "LS",
    "MultiEdit",
    "Read",
    "Task",
    "TodoWrite",
    "WebFetch",
    "WebSearch",
    "Write",
];

impl Event {
    const fn new(name: &'static str, fires_on: HookEvent) -> Self {
        Self { name, fires_on }
    }

    fn named(name: &str) -> Option<&'static Self> {
        EVENTS.iter().find(|event| event.name == name)
    }
}

enum Matcher<'a> {
    Everything,
    Names(&'a str),
    Pattern(Regex),
    Unreadable,
}

impl<'a> Matcher<'a> {
    fn read(matcher: Option<&'a str>) -> Self {
        let matcher = matcher.map(str::trim).unwrap_or_default();
        let is_list = matcher
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || "_- ,|".contains(ch));
        match matcher {
            "" | "*" => Self::Everything,
            names if is_list => Self::Names(names),
            pattern => RegexBuilder::new(pattern)
                .size_limit(MAX_MATCHER_BYTES)
                .build()
                .map_or(Self::Unreadable, Self::Pattern),
        }
    }

    fn accepts(&self, value: &str) -> bool {
        match self {
            Self::Everything => true,
            Self::Names(names) => names.split(['|', ',']).any(|name| name.trim() == value),
            Self::Pattern(pattern) => pattern.is_match(value),
            Self::Unreadable => false,
        }
    }
}

#[must_use]
pub fn matcher_accepts(matcher: Option<&str>, value: &str) -> bool {
    Matcher::read(matcher).accepts(value)
}

pub(super) fn hooks(bundle: &mut Bundle<'_>, declared: Option<Value>) {
    let mut files = BTreeSet::new();
    add_file(bundle, DEFAULT_FILE.to_string(), &mut files);
    add_declared(bundle, declared.unwrap_or_default(), &mut files);
    if !RUNS_IN_A_SANDBOX && !bundle.hooks.is_empty() {
        let events = bundle.hooks.iter().map(ImportedHook::trigger);
        let part = format!("hooks on {}", quoted(&unique(events)));
        bundle.leave_out(
            part,
            "Codewhale runs a plugin's hooks only inside an OS sandbox, and has none on this system",
        );
        bundle.hooks.clear();
    }
    report(bundle);
}

fn unique(names: impl Iterator<Item = String>) -> Vec<String> {
    names.collect::<BTreeSet<_>>().into_iter().collect()
}

fn report(bundle: &mut Bundle<'_>) {
    let events_except = |others: [HookEvent; 2]| {
        let names = bundle
            .hooks
            .iter()
            .filter(|hook| !others.contains(&hook.fires_on))
            .map(|hook| hook.event.clone());
        quoted(&unique(names))
    };
    let ignored = events_except([HookEvent::ToolCallBefore, HookEvent::MessageSubmit]);
    let terminal = events_except([HookEvent::ToolCallBefore, HookEvent::ToolCallAfter]);
    if bundle.hooks.is_empty() {
        return;
    }
    let mut reason = "they run in the OS sandbox without network access, and can change only your project and the plugin's own data".to_string();
    if !ignored.is_empty() {
        reason.push_str(&format!(
            ". Codewhale ignores what hooks on {ignored} print, so they cannot add context or keep a turn going"
        ));
    }
    if !terminal.is_empty() {
        reason.push_str(&format!(
            ". Hooks on {terminal} run in the terminal, not in the desktop app"
        ));
    }
    bundle.notice("hooks", reason);
}

fn add_file(bundle: &mut Bundle<'_>, relative: String, files: &mut BTreeSet<String>) {
    if !files.insert(relative.clone()) {
        return;
    }
    match bundle.read_json(&relative) {
        Ok(None) => {}
        Ok(Some(Value::Object(document))) => add_document(bundle, document, &relative),
        Ok(Some(_)) => bundle.leave_out(
            format!("hooks in `{relative}`"),
            "the file is not a JSON object",
        ),
        Err(reason) => bundle.leave_out(format!("hooks in `{relative}`"), reason),
    }
}

fn add_declared(bundle: &mut Bundle<'_>, declared: Value, files: &mut BTreeSet<String>) {
    match declared {
        Value::Null => {}
        Value::String(location) => {
            if let Some(relative) = contained_path(bundle, "hook file", &location) {
                add_file(bundle, relative, files);
            }
        }
        Value::Array(entries) => {
            for entry in entries {
                add_declared(bundle, entry, files);
            }
        }
        Value::Object(document) => add_document(bundle, document, "the manifest"),
        _ => bundle.leave_out("hooks", "`hooks` in the manifest is not a list of hooks"),
    }
}

fn add_document(bundle: &mut Bundle<'_>, mut document: Map<String, Value>, source: &str) {
    if let Some(modules) = document
        .remove("modules")
        .filter(|modules| !is_empty_value(modules))
    {
        let names = modules
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect::<Vec<_>>();
        bundle.leave_out(
            format!("hook modules ({})", quoted(&names)),
            "they are JavaScript that runs inside Claude Code, and Codewhale cannot load it",
        );
    }
    let events = match document.remove("hooks") {
        Some(Value::Object(events)) => events,
        Some(_) => {
            bundle.leave_out(format!("hooks in `{source}`"), "`hooks` is not an object");
            return;
        }
        None => {
            document.retain(|_, value| value.is_array());
            document
        }
    };
    for (name, groups) in events {
        let Some(event) = Event::named(&name) else {
            if !is_empty_value(&groups) {
                bundle.leave_out(
                    format!("hooks on `{name}`"),
                    "Codewhale has no event like it",
                );
            }
            continue;
        };
        let Value::Array(groups) = groups else {
            bundle.leave_out(format!("hooks on `{name}`"), "they are not a list");
            continue;
        };
        for group in groups {
            add_group(bundle, event, group);
        }
    }
}

fn add_group(bundle: &mut Bundle<'_>, event: &Event, mut group: Value) {
    let matcher = group["matcher"]
        .as_str()
        .filter(|matcher| !matcher.trim().is_empty())
        .map(str::to_string);
    let Some(Value::Array(handlers)) = group.get_mut("hooks").map(Value::take) else {
        bundle.leave_out(
            format!("a hook on `{}`", event.name),
            "its entry has no `hooks` list",
        );
        return;
    };
    for handler in handlers {
        let mut hook = ImportedHook {
            event: event.name.to_string(),
            fires_on: event.fires_on,
            matcher: matcher.clone(),
            only_if: handler["if"].as_str().map(str::to_string),
            command: String::new(),
            args: None,
            timeout_secs: DEFAULT_TIMEOUT_SECS,
            blocks_on_failure: handler["onFailure"] == "block",
        };
        let read = read_handler(&mut hook, &handler);
        let part = format!("hook on `{}`", hook.trigger());
        match read {
            Err(reason) => bundle.leave_out(part, reason),
            Ok(()) if bundle.hooks.contains(&hook) => {}
            Ok(()) if bundle.hooks.len() == MAX_HOOKS => {
                bundle.leave_out(part, format!("one plugin can bring {MAX_HOOKS} hooks"));
            }
            Ok(()) => bundle.hooks.push(hook),
        }
    }
}

fn read_handler(hook: &mut ImportedHook, handler: &Value) -> Result<(), String> {
    match handler["type"].as_str() {
        Some("command") => {}
        Some(kind) => {
            return Err(format!(
                "it is of the type `{kind}`, and Codewhale runs command hooks only"
            ));
        }
        None => return Err("it has no type".to_string()),
    }
    if handler["shell"] == "powershell" {
        return Err("it is written for PowerShell, and Codewhale runs hooks with sh".to_string());
    }
    let is_awaited = matches!(
        hook.fires_on,
        HookEvent::ToolCallBefore | HookEvent::MessageSubmit
    );
    if is_awaited && (handler["async"] == true || handler["asyncRewake"] == true) {
        return Err(
            "it runs in the background in Claude, and Codewhale waits for hooks on this event"
                .to_string(),
        );
    }
    let folders = |text: &str| fill_folders(text, |folder| folder.token().to_string());
    let command = handler["command"]
        .as_str()
        .map(str::trim)
        .filter(|command| !command.is_empty())
        .ok_or("it has no command")?;
    hook.args = match &handler["args"] {
        Value::Null => None,
        Value::Array(args) => Some(
            args.iter()
                .map(|arg| arg.as_str().map(folders))
                .collect::<Option<Vec<_>>>()
                .ok_or("an argument is not text")?,
        ),
        _ => return Err("its arguments are not a list".to_string()),
    };
    hook.command = if hook.args.is_some() {
        folders(command)
    } else {
        command.to_string()
    };
    check_command(&hook.command_line())?;
    if hook.args.is_some() && hook.command.starts_with(Folder::Data.token()) {
        return Err(
            "it starts a program from the plugin's data folder, and Codewhale runs only what came with the reviewed package"
                .to_string(),
        );
    }
    if let Some(seconds) = handler["timeout"].as_f64().filter(|seconds| *seconds > 0.0) {
        hook.timeout_secs = (seconds.ceil() as u64).clamp(1, MAX_TIMEOUT_SECS);
    }
    never_runs(hook).map_or(Ok(()), Err)
}

fn check_command(line: &str) -> Result<(), String> {
    if line.chars().count() > MAX_COMMAND_CHARS {
        return Err(format!(
            "its command is longer than {MAX_COMMAND_CHARS} characters"
        ));
    }
    if line
        .chars()
        .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\t'))
    {
        return Err("its command contains control characters".to_string());
    }
    if line
        .split(|ch: char| ch.is_whitespace() || "\"'=;|&()".contains(ch))
        .any(looks_like_literal_credential)
    {
        return Err("its command contains a fixed value that looks like a credential. A plugin must read credentials from the environment".to_string());
    }
    if let Some((_, setting)) = line.split_once("${user_config.") {
        let setting = setting.split('}').next().unwrap_or_default();
        return Err(format!(
            "its command needs the plugin setting `{setting}`. A hook can read a setting only from its environment"
        ));
    }
    Ok(())
}

fn never_runs(hook: &ImportedHook) -> Option<String> {
    let matcher = hook.matcher.as_deref();
    let read = Matcher::read(matcher);
    if matches!(read, Matcher::Unreadable) {
        return Some(format!(
            "Codewhale cannot read its matcher `{}`",
            matcher.unwrap_or_default()
        ));
    }
    if hook.only_if.is_some()
        && !matches!(
            hook.event.as_str(),
            "PreToolUse" | "PostToolUse" | "PostToolUseFailure"
        )
    {
        return Some("it has an `if` rule, and those apply to tool calls only".to_string());
    }
    let accepts = |values: &[&str]| values.iter().any(|value| read.accepts(value));
    let is_connector = |text: &str| text.contains("mcp");
    let reason = match hook.event.as_str() {
        "PreToolUse" | "PostToolUse" | "PostToolUseFailure" => {
            let rule = hook
                .only_if
                .as_deref()
                .and_then(|rule| rule.split('(').next())
                .map(str::trim);
            return match (matcher, rule) {
                (_, Some(tool)) if !TOOLS.contains(&tool) && !is_connector(tool) => {
                    Some(format!("Codewhale has no tool called `{tool}`"))
                }
                (Some(matcher), _) if !accepts(TOOLS) && !is_connector(matcher) => Some(format!(
                    "Codewhale has no tool that its matcher `{matcher}` accepts"
                )),
                _ => None,
            };
        }
        "SessionStart" if !accepts(&["startup"]) => {
            "Codewhale runs these hooks only when a conversation starts"
        }
        "SubagentStart" | "SubagentStop" if !accepts(&["general-purpose"]) => {
            "Codewhale does not tell hooks which sub-agent runs"
        }
        "SessionEnd" if !accepts(&["prompt_input_exit"]) => {
            "Codewhale runs these hooks only when you quit"
        }
        "StopFailure" if !accepts(&["unknown"]) => {
            "Codewhale does not tell hooks what kind of error it was"
        }
        "PreCompact" if !accepts(&["auto", "manual"]) => {
            "its matcher accepts neither `auto` nor `manual`"
        }
        _ => return None,
    };
    Some(reason.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_matcher_is_a_list_of_names_or_a_pattern() {
        for (matcher, value, accepted) in [
            (None, "Bash", true),
            (Some("*"), "Bash", true),
            (Some(""), "Bash", true),
            (Some("Edit|Write"), "Write", true),
            (Some("Edit, Write"), "Write", true),
            (Some("Edit"), "MultiEdit", false),
            (Some("Edit.*"), "MultiEdit", true),
            (Some("^Edit$"), "MultiEdit", false),
            (Some("mcp__memory"), "mcp__memory__read", false),
            (Some("mcp__memory__.*"), "mcp__memory__read", true),
            (Some("("), "Bash", false),
        ] {
            assert_eq!(
                matcher_accepts(matcher, value),
                accepted,
                "{matcher:?} {value}"
            );
        }
    }
}
