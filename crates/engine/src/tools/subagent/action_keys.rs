use serde_json::{Map, Value};

use super::AgentToolAction;
use crate::tools::spec::ToolError;

type KeyGroup = &'static [&'static str];

const AGENT_REF: KeyGroup = &["agent_id", "id", "session_name", "name"];

const START: &[KeyGroup] = &[
    &["prompt", "message", "objective"],
    &["items"],
    &["name", "session_name"],
    &["type", "agent_type", "agent_name"],
    &["role", "agent_role"],
    &["profile", "fleet_profile", "roster_profile"],
    &["model"],
    &["model_strength", "modelStrength"],
    &["thinking", "reasoning_effort", "reasoningEffort"],
    &["allowed_tools"],
    &["disallowed_tools"],
    &["inherit_disallowed_tools", "inheritDisallowedTools"],
    &["detached"],
    &["worktree", "isolate_worktree", "isolateWorktree"],
    &["isolation"],
    &[
        "worktree_branch",
        "worktreeBranch",
        "branch_name",
        "branchName",
        "branch",
    ],
    &[
        "worktree_path",
        "worktreePath",
        "worktree_dir",
        "worktreeDir",
    ],
    &["worktree_base", "worktreeBase", "base_ref", "baseRef"],
    &["workspace_policy", "workspacePolicy"],
    &["cwd"],
    &["write_roots"],
    &["exact_files"],
    &["coordination_contracts"],
    &["write_authority", "writeAuthority"],
    &["deliverables"],
    &["expected_artifact", "expectedArtifact"],
    &["deliberate"],
    &["dependencies"],
    &["acceptance"],
    &["resident_file"],
    &["fork"],
    &["fork_context", "forkContext", "inherit_context"],
    &["resume_from", "resumeFrom"],
    &["shards", "tasks"],
    &["count", "n"],
    &["verbose"],
    &["max_depth", "maxDepth", "max_spawn_depth"],
    &["max_steps", "maxSteps"],
    &["wall_time_secs", "wallTimeSecs"],
    &["max_output_tokens", "maxOutputTokens"],
    &["remote"],
    &["runtime"],
];
const ROSTER: &[KeyGroup] = &[&["offset"], &["limit"]];
const STATUS: &[KeyGroup] = &[
    AGENT_REF,
    &["detail", "verbose"],
    &["include_archived", "includeArchived"],
    &["offset"],
    &["limit"],
];
const MESSAGE: &[KeyGroup] = &[AGENT_REF, &["message", "text"]];
const FOLLOWUP: &[KeyGroup] = &[
    AGENT_REF,
    &["agent_ids"],
    &["all_parked"],
    &["message", "text"],
];
const INTERRUPT: &[KeyGroup] = &[AGENT_REF, &["reason"]];
const WAIT: &[KeyGroup] = &[AGENT_REF, &["until"], &["timeout_secs", "timeout"]];
const CANCEL: &[KeyGroup] = &[AGENT_REF];
const CLAIM: &[KeyGroup] = &[
    &["write_roots"],
    &["exact_files"],
    &["coordination_contracts"],
];
const RELEASE: &[KeyGroup] = &[AGENT_REF];
const POST_BOARD: &[KeyGroup] = &[&["body", "message", "text"], &["channel"], &["mentions"]];
const READ_BOARD: &[KeyGroup] = &[
    &["since"],
    &["channel"],
    &["limit"],
    &["include_status", "status"],
];
const WAIT_BOARD: &[KeyGroup] = &[
    &["since"],
    &["channel"],
    &["mentions_only"],
    &["timeout_secs"],
];
const PLAN: &[KeyGroup] = &[
    &["title"],
    &["goal"],
    &["worker_tasks", "tasks"],
    &["threads"],
];
const SWITCH_MODEL: &[KeyGroup] = &[AGENT_REF, &["model"], &["thinking"], &["reason"]];

const ALL_ACTIONS: [AgentToolAction; 16] = [
    AgentToolAction::Start,
    AgentToolAction::Roster,
    AgentToolAction::Status,
    AgentToolAction::Peek,
    AgentToolAction::Message,
    AgentToolAction::Followup,
    AgentToolAction::Interrupt,
    AgentToolAction::Wait,
    AgentToolAction::Cancel,
    AgentToolAction::Claim,
    AgentToolAction::Release,
    AgentToolAction::PostBoard,
    AgentToolAction::ReadBoard,
    AgentToolAction::WaitBoard,
    AgentToolAction::Plan,
    AgentToolAction::SwitchModel,
];

const GOAL_FIELDS: &[&str] = &["title", "line"];
const THREAD_FIELDS: &[&str] = &["id", "title", "goal", "tasks"];
const MAX_LISTED_FIELDS: usize = 12;

fn groups(action: AgentToolAction) -> &'static [KeyGroup] {
    match action {
        AgentToolAction::Start => START,
        AgentToolAction::Roster => ROSTER,
        AgentToolAction::Status | AgentToolAction::Peek => STATUS,
        AgentToolAction::Message => MESSAGE,
        AgentToolAction::Followup => FOLLOWUP,
        AgentToolAction::Interrupt => INTERRUPT,
        AgentToolAction::Wait => WAIT,
        AgentToolAction::Cancel => CANCEL,
        AgentToolAction::Claim => CLAIM,
        AgentToolAction::Release => RELEASE,
        AgentToolAction::PostBoard => POST_BOARD,
        AgentToolAction::ReadBoard => READ_BOARD,
        AgentToolAction::WaitBoard => WAIT_BOARD,
        AgentToolAction::Plan => PLAN,
        AgentToolAction::SwitchModel => SWITCH_MODEL,
    }
}

fn accepts(action: AgentToolAction, key: &str) -> bool {
    groups(action).iter().any(|group| group.contains(&key))
}

fn present<'a>(object: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    object.get(key).filter(|value| !value.is_null())
}

fn closest<'a>(
    key: &str,
    candidates: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Option<&'a str> {
    let wanted = key.to_ascii_lowercase();
    candidates
        .into_iter()
        .filter_map(|(spelling, canonical)| {
            let spelling = spelling.to_ascii_lowercase();
            let distance = codewhale_config::suggest::edit_distance(&wanted, &spelling);
            let related = distance <= 2
                || (wanted.len() >= 3 && spelling.contains(&wanted))
                || (spelling.len() >= 3 && wanted.contains(&spelling));
            related.then_some((distance, canonical))
        })
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, canonical)| canonical)
}

fn canonical_fields(action: AgentToolAction) -> Vec<&'static str> {
    let mut fields = Vec::new();
    for group in groups(action) {
        if !fields.contains(&group[0]) {
            fields.push(group[0]);
        }
    }
    fields
}

fn unknown_key_message(action: AgentToolAction, key: &str) -> String {
    let name = action.canonical_name();
    let mut parts = vec![format!("agent action={name} does not accept '{key}'.")];
    let suggestion = closest(
        key,
        groups(action)
            .iter()
            .flat_map(|group| group.iter().map(move |spelling| (*spelling, group[0]))),
    );
    if let Some(suggestion) = suggestion {
        parts.push(format!("Did you mean '{suggestion}'?"));
    }
    let mut elsewhere: Vec<&str> = Vec::new();
    for other in ALL_ACTIONS {
        let other_name = other.canonical_name();
        if other != action && accepts(other, key) && !elsewhere.contains(&other_name) {
            elsewhere.push(other_name);
        }
    }
    if !elsewhere.is_empty() {
        parts.push(format!(
            "'{key}' belongs to action={}.",
            elsewhere.join(" or action=")
        ));
    }
    let fields = canonical_fields(action);
    parts.push(if fields.is_empty() {
        format!("action={name} takes no other fields.")
    } else if fields.len() <= MAX_LISTED_FIELDS {
        format!("Accepted: {}.", fields.join(", "))
    } else {
        format!("See the agent schema for action={name} fields.")
    });
    parts.join(" ")
}

fn nested_unknown_message(path: &str, key: &str, fields: &[&'static str]) -> String {
    let mut parts = vec![format!("'{path}.{key}' is not a recognized field.")];
    if let Some(suggestion) = closest(key, fields.iter().map(|field| (*field, *field))) {
        parts.push(format!("Did you mean '{path}.{suggestion}'?"));
    }
    parts.push(format!("{path} accepts: {}.", fields.join(", ")));
    parts.join(" ")
}

fn expect_string(path: &str, value: &Value) -> Result<(), ToolError> {
    if value.is_null() || value.is_string() {
        Ok(())
    } else {
        Err(codewhale_tools::type_mismatch(path, value, "a string"))
    }
}

fn expect_string_list(path: &str, value: &Value) -> Result<(), ToolError> {
    let items = value
        .as_array()
        .ok_or_else(|| codewhale_tools::type_mismatch(path, value, "an array of strings"))?;
    for item in items {
        if !item.is_string() {
            return Err(codewhale_tools::type_mismatch(
                &format!("{path}[]"),
                item,
                "a string",
            ));
        }
    }
    Ok(())
}

fn validate_plan(object: &Map<String, Value>) -> Result<(), ToolError> {
    if let Some(goal) = present(object, "goal") {
        let goal = goal.as_object().ok_or_else(|| {
            codewhale_tools::type_mismatch("goal", goal, "an object {title, line}")
        })?;
        for (key, value) in goal {
            if !GOAL_FIELDS.contains(&key.as_str()) {
                return Err(ToolError::invalid_input(nested_unknown_message(
                    "goal",
                    key,
                    GOAL_FIELDS,
                )));
            }
            expect_string(&format!("goal.{key}"), value)?;
        }
        for key in GOAL_FIELDS {
            if goal
                .get(*key)
                .and_then(Value::as_str)
                .is_none_or(|s| s.trim().is_empty())
            {
                return Err(ToolError::invalid_input(format!(
                    "agent action=plan requires a nonempty goal.{key}"
                )));
            }
        }
    }
    if present(object, "worker_tasks").is_some() && present(object, "tasks").is_some() {
        return Err(ToolError::invalid_input(
            "agent action=plan takes worker_tasks or its alias tasks, not both.",
        ));
    }
    for key in ["worker_tasks", "tasks"] {
        let Some(tasks) = present(object, key) else {
            continue;
        };
        let tasks = tasks.as_object().ok_or_else(|| {
            codewhale_tools::type_mismatch(key, tasks, "an object mapping worker name to task")
        })?;
        for (worker, task) in tasks {
            if !task.is_string() {
                return Err(codewhale_tools::type_mismatch(
                    &format!("{key}.{worker}"),
                    task,
                    "a string",
                ));
            }
        }
    }
    if let Some(threads) = present(object, "threads") {
        let threads = threads.as_array().ok_or_else(|| {
            codewhale_tools::type_mismatch("threads", threads, "an array of thread objects")
        })?;
        for (index, thread) in threads.iter().enumerate() {
            let path = format!("threads[{index}]");
            let thread = thread.as_object().ok_or_else(|| {
                codewhale_tools::type_mismatch(&path, thread, "an object {id, title, goal, tasks}")
            })?;
            for (key, value) in thread {
                match key.as_str() {
                    "tasks" if !value.is_null() => {
                        expect_string_list(&format!("{path}.tasks"), value)?;
                    }
                    "tasks" => {}
                    "id" | "title" | "goal" => expect_string(&format!("{path}.{key}"), value)?,
                    _ => {
                        return Err(ToolError::invalid_input(nested_unknown_message(
                            &path,
                            key,
                            THREAD_FIELDS,
                        )));
                    }
                }
            }
        }
    }
    if !["title", "goal", "worker_tasks", "tasks", "threads"]
        .iter()
        .any(|key| {
            present(object, key).is_some_and(|v| match v {
                Value::String(text) => !text.trim().is_empty(),
                Value::Object(items) => !items.is_empty(),
                Value::Array(items) => !items.is_empty(),
                _ => false,
            })
        })
    {
        return Err(ToolError::invalid_input(
            "agent action=plan needs a title, goal, worker_tasks or threads.",
        ));
    }
    Ok(())
}

fn validate_timeout(object: &Map<String, Value>, keys: &[&str]) -> Result<(), ToolError> {
    for key in keys {
        if let Some(value) = present(object, key)
            && codewhale_tools::json_nonnegative_integer(value).is_none()
        {
            return Err(codewhale_tools::type_mismatch(
                key,
                value,
                "a whole number of seconds",
            ));
        }
    }
    Ok(())
}

pub(super) fn validate_agent_action_input(
    action: AgentToolAction,
    input: &Value,
) -> Result<(), ToolError> {
    let Some(object) = input.as_object() else {
        return Ok(());
    };
    let mut unknown: Vec<&str> = object
        .iter()
        .filter(|(key, value)| {
            !value.is_null() && !matches!(key.as_str(), "action" | "op") && !accepts(action, key)
        })
        .map(|(key, _)| key.as_str())
        .collect();
    unknown.sort_unstable();
    if !unknown.is_empty() {
        let message = unknown
            .iter()
            .map(|key| unknown_key_message(action, key))
            .collect::<Vec<_>>()
            .join(" ");
        return Err(ToolError::invalid_input(message));
    }
    match action {
        AgentToolAction::Plan => validate_plan(object)?,
        AgentToolAction::PostBoard => {
            if let Some(mentions) = present(object, "mentions") {
                expect_string_list("mentions", mentions)?;
            }
        }
        AgentToolAction::Wait => validate_timeout(object, &["timeout_secs", "timeout"])?,
        AgentToolAction::WaitBoard => validate_timeout(object, &["timeout_secs"])?,
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rejected(action: AgentToolAction, input: Value) -> String {
        validate_agent_action_input(action, &input)
            .expect_err("input must be refused")
            .to_string()
    }

    #[test]
    fn every_parser_spelling_stays_accepted() {
        let cases = [
            (
                AgentToolAction::Start,
                json!({"op": "spawn", "objective": "x", "agent_name": "explore", "reasoningEffort": "low",
                    "isolateWorktree": false, "forkContext": true, "resumeFrom": null, "tasks": ["a"],
                    "maxSteps": 3, "wallTimeSecs": 9, "verbose": true, "remote": null}),
            ),
            (
                AgentToolAction::Status,
                json!({"action": "inspect", "session_name": "w", "verbose": true, "includeArchived": true, "offset": 0, "limit": 5}),
            ),
            (AgentToolAction::Message, json!({"id": "a", "text": "hi"})),
            (
                AgentToolAction::Followup,
                json!({"agent_ids": ["a"], "message": "go"}),
            ),
            (
                AgentToolAction::Interrupt,
                json!({"name": "a", "reason": "stale"}),
            ),
            (
                AgentToolAction::Wait,
                json!({"action": "join", "until": "all", "timeout": 5}),
            ),
            (
                AgentToolAction::PostBoard,
                json!({"text": "hi", "channel": "#ci", "mentions": ["scout-a"]}),
            ),
            (
                AgentToolAction::ReadBoard,
                json!({"since": 0, "status": true, "limit": 5}),
            ),
            (
                AgentToolAction::WaitBoard,
                json!({"since": 1, "mentions_only": true, "timeout_secs": 5}),
            ),
            (
                AgentToolAction::Plan,
                json!({"title": "t", "goal": {"title": "g", "line": "l"}, "tasks": {"w": "do"},
                    "threads": [{"id": "t1", "title": "T", "goal": "G", "tasks": ["w"]}]}),
            ),
            (
                AgentToolAction::SwitchModel,
                json!({"agent_id": "a", "model": "p/m", "thinking": "high", "reason": "429"}),
            ),
            (
                AgentToolAction::Claim,
                json!({"write_roots": ["src"], "exact_files": [], "coordination_contracts": ["c"]}),
            ),
            (AgentToolAction::Release, json!({"agent_id": "a"})),
            (AgentToolAction::Roster, json!({"action": "members"})),
        ];
        for (action, input) in cases {
            validate_agent_action_input(action, &input)
                .unwrap_or_else(|error| panic!("{action:?} {input}: {error}"));
        }
    }

    #[test]
    fn null_fields_from_strict_providers_are_treated_as_absent() {
        validate_agent_action_input(
            AgentToolAction::Wait,
            &json!({"action": "wait", "prompt": null, "goal": null, "agent_ids": null}),
        )
        .expect("null placeholders are not supplied values");
    }

    #[test]
    fn unknown_key_names_the_close_spelling_and_its_owner() {
        let error = rejected(
            AgentToolAction::WaitBoard,
            json!({"action": "wait_board", "timeout": 5}),
        );
        assert!(error.contains("does not accept 'timeout'"), "{error}");
        assert!(error.contains("Did you mean 'timeout_secs'"), "{error}");
        assert!(error.contains("belongs to action=wait"), "{error}");

        let error = rejected(
            AgentToolAction::Cancel,
            json!({"action": "cancel", "agent_id": "a", "reason": "done"}),
        );
        assert!(
            error.contains("belongs to action=interrupt or action=switch_model"),
            "{error}"
        );
        assert!(error.contains("Accepted: agent_id."), "{error}");

        let error = rejected(
            AgentToolAction::Wait,
            json!({"action": "wait", "prompt": "do it", "timeout_scs": 5}),
        );
        assert!(error.contains("belongs to action=start"), "{error}");
        assert!(error.contains("Did you mean 'timeout_secs'"), "{error}");

        let error = rejected(
            AgentToolAction::Roster,
            json!({"action": "roster", "prompt": "go"}),
        );
        assert!(error.contains("Accepted: offset, limit."), "{error}");
    }

    #[test]
    fn start_rejects_unrecognized_fields_without_listing_its_whole_surface() {
        let error = rejected(
            AgentToolAction::Start,
            json!({"prompt": "x", "write_root": ["src"]}),
        );
        assert!(error.contains("Did you mean 'write_roots'"), "{error}");
        assert!(error.contains("See the agent schema"), "{error}");
    }

    #[test]
    fn plan_objects_reject_unknown_fields_and_wrong_types() {
        let error = rejected(
            AgentToolAction::Plan,
            json!({"action": "plan", "goal": {"title": "g", "line_ok": "l"}}),
        );
        assert!(error.contains("'goal.line_ok'"), "{error}");
        assert!(error.contains("Did you mean 'goal.line'"), "{error}");

        for (input, needle) in [
            (json!({}), "needs a title"),
            (json!({"goal": {"title":"x"}}), "goal.line"),
            (json!({"goal": {"line":"x"}}), "goal.title"),
            (json!({"goal": "ship it"}), "field 'goal'"),
            (json!({"goal": {"line": 3}}), "field 'goal.line'"),
            (
                json!({"worker_tasks": {"w": ["a"]}}),
                "field 'worker_tasks.w'",
            ),
            (json!({"worker_tasks": ["w"]}), "field 'worker_tasks'"),
            (
                json!({"worker_tasks": {"w": "a"}, "tasks": {"v": "b"}}),
                "not both",
            ),
            (json!({"threads": {"id": "t"}}), "field 'threads'"),
            (
                json!({"threads": [{"id": "t", "owner": "w"}]}),
                "'threads[0].owner'",
            ),
            (
                json!({"threads": [{"tasks": "w"}]}),
                "field 'threads[0].tasks'",
            ),
        ] {
            let error = rejected(AgentToolAction::Plan, input.clone());
            assert!(error.contains(needle), "{input}: {error}");
        }
    }

    #[test]
    fn typed_hidden_fields_refuse_wrong_shapes() {
        let error = rejected(
            AgentToolAction::PostBoard,
            json!({"body": "hi", "mentions": "scout-a"}),
        );
        assert!(error.contains("field 'mentions'"), "{error}");
        let error = rejected(AgentToolAction::Wait, json!({"timeout_secs": "soon"}));
        assert!(error.contains("field 'timeout_secs'"), "{error}");
        let error = rejected(AgentToolAction::WaitBoard, json!({"timeout_secs": -1}));
        assert!(error.contains("field 'timeout_secs'"), "{error}");
    }
}
