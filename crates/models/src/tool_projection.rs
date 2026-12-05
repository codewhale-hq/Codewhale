use serde_json::Value;

use crate::schema_sanitize::{
    KimiParameterSchemaError, drop_dependent_keywords, root_union_branches_keep_required,
    root_union_is_all_objects, sanitize, sanitize_for_kimi_parameters, sanitize_for_responses,
    sanitize_for_strict, strict_schema_supported,
};

pub const TOOL_PROJECTION_WARNING_MAX_NAMES: usize = 8;
pub const TOOL_PROJECTION_WARNING_MAX_NAME_CHARS: usize = 64;

/// Return a privacy-safe, display-bounded sample of omitted wire tool names.
///
/// MCP catalogs may contain thousands of tools and their names are supplied by
/// external servers. Keep the exact count separately, but never let one route
/// diagnostic flood a transcript, toast, or runtime record.
#[must_use]
pub fn bounded_tool_projection_warning_names(omitted_tool_names: &[String]) -> Vec<String> {
    omitted_tool_names
        .iter()
        .take(TOOL_PROJECTION_WARNING_MAX_NAMES)
        .map(|name| {
            let cleaned: String = name
                .chars()
                .filter(|c| !c.is_control() && !codewhale_sanitize::sanitize::is_bidi_control(*c))
                .collect();
            let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
            let collapsed = if collapsed.is_empty() {
                "<unnamed>".to_string()
            } else {
                collapsed
            };
            if collapsed.chars().count() <= TOOL_PROJECTION_WARNING_MAX_NAME_CHARS {
                return collapsed;
            }
            let mut out: String = collapsed
                .chars()
                .take(TOOL_PROJECTION_WARNING_MAX_NAME_CHARS - 1)
                .collect();
            out.push('…');
            out
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteToolProjection {
    Exact {
        strict_honored: bool,
    },
    Relaxed {
        strict_honored: bool,
    },
    RelaxedNonStrict,
    Mfjs {
        strict_honored: bool,
    },
    /// xAI chat lane: like [`RouteToolProjection::Relaxed`], but a root
    /// `oneOf` / `anyOf` union whose every branch is an object schema is a
    /// documented-good parameters root and passes through with its branch
    /// structure preserved instead of being flattened into one merged
    /// object. Every other root keeps the Responses-style pass.
    XaiChat {
        strict_honored: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum ToolSchemaProjection {
    Exact {
        parameters: Value,
        strict: Option<bool>,
        constraint_note: Option<String>,
    },
    Relaxed {
        parameters: Value,
        strict: Option<bool>,
        constraint_note: Option<String>,
    },
    Omitted {
        reason: KimiParameterSchemaError,
    },
}

fn non_strict_flag(strict_intent: Option<bool>, strict_honored: bool) -> Option<bool> {
    match (strict_intent, strict_honored) {
        (_, false) => None,
        (Some(true), true) => None,
        (other, true) => other,
    }
}

fn projected(
    input_schema: &Value,
    strict_intent: Option<bool>,
    parameters: Value,
    strict: Option<bool>,
    constraint_note: Option<String>,
) -> ToolSchemaProjection {
    if parameters == *input_schema && strict == strict_intent && constraint_note.is_none() {
        ToolSchemaProjection::Exact {
            parameters,
            strict,
            constraint_note,
        }
    } else {
        ToolSchemaProjection::Relaxed {
            parameters,
            strict,
            constraint_note,
        }
    }
}

#[must_use]
pub fn project_tool_schema(
    route: RouteToolProjection,
    input_schema: &Value,
    strict_intent: Option<bool>,
) -> ToolSchemaProjection {
    match route {
        RouteToolProjection::Exact { strict_honored } => {
            let mut parameters = input_schema.clone();
            let strict = if strict_intent == Some(true)
                && strict_honored
                && strict_schema_supported(input_schema)
            {
                sanitize_for_strict(&mut parameters);
                Some(true)
            } else {
                non_strict_flag(strict_intent, strict_honored)
            };
            projected(input_schema, strict_intent, parameters, strict, None)
        }
        RouteToolProjection::Relaxed { strict_honored }
        | RouteToolProjection::XaiChat { strict_honored } => {
            let mut parameters = input_schema.clone();
            let constraint_note = if matches!(route, RouteToolProjection::XaiChat { .. })
                && root_union_is_all_objects(input_schema)
                && root_union_branches_keep_required(input_schema)
            {
                // xAI documents a root union of object branches as a
                // valid parameters root: keep the variants and their
                // `required` groups instead of folding them into one
                // merged object. The shared pass still normalizes
                // nested schemas and drops dependent keywords.
                let dependent_note = drop_dependent_keywords(&mut parameters);
                sanitize(&mut parameters);
                dependent_note
            } else {
                sanitize_for_responses(&mut parameters)
            };
            let strict = if strict_intent == Some(true)
                && strict_honored
                && strict_schema_supported(input_schema)
                && strict_schema_supported(&parameters)
            {
                sanitize_for_strict(&mut parameters);
                Some(true)
            } else {
                non_strict_flag(strict_intent, strict_honored)
            };
            projected(
                input_schema,
                strict_intent,
                parameters,
                strict,
                constraint_note,
            )
        }
        RouteToolProjection::RelaxedNonStrict => {
            let mut parameters = input_schema.clone();
            let constraint_note = sanitize_for_responses(&mut parameters);
            projected(
                input_schema,
                strict_intent,
                parameters,
                Some(false),
                constraint_note,
            )
        }
        RouteToolProjection::Mfjs { strict_honored } => {
            let strict_shape = strict_intent == Some(true)
                && strict_honored
                && strict_schema_supported(input_schema);
            let mut parameters = input_schema.clone();
            if strict_shape {
                sanitize_for_strict(&mut parameters);
            }
            match sanitize_for_kimi_parameters(&mut parameters) {
                Ok(constraint_note) => projected(
                    input_schema,
                    strict_intent,
                    parameters,
                    if strict_shape {
                        Some(true)
                    } else {
                        non_strict_flag(strict_intent, strict_honored)
                    },
                    constraint_note,
                ),
                Err(reason) => ToolSchemaProjection::Omitted { reason },
            }
        }
    }
}

#[must_use]
pub fn description_with_constraint_note(
    description: &str,
    constraint_note: Option<String>,
) -> String {
    match constraint_note {
        None => description.to_string(),
        Some(note) if description.trim().is_empty() => note,
        Some(note) => format!("{}\n\n{}", description.trim(), note),
    }
}

#[must_use]
pub fn forced_tool_name(tool_choice: &Value) -> Option<&str> {
    if let Some(name) = tool_choice.as_str() {
        return (!matches!(name, "auto" | "none" | "any" | "required")).then_some(name);
    }
    match tool_choice.get("type").and_then(Value::as_str) {
        Some("tool") => tool_choice.get("name").and_then(Value::as_str),
        Some("function") => tool_choice.get("name").and_then(Value::as_str).or_else(|| {
            tool_choice
                .pointer("/function/name")
                .and_then(Value::as_str)
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn projected_parameters(projection: ToolSchemaProjection) -> (Value, Option<String>) {
        match projection {
            ToolSchemaProjection::Exact {
                parameters,
                constraint_note,
                ..
            }
            | ToolSchemaProjection::Relaxed {
                parameters,
                constraint_note,
                ..
            } => (parameters, constraint_note),
            ToolSchemaProjection::Omitted { reason } => {
                panic!("this schema must never be omitted from the route: {reason:?}")
            }
        }
    }

    /// A root `oneOf` whose every branch declares `type: "object"` is a
    /// documented-good xAI parameters root: the `XaiChat` route must keep
    /// the union verbatim instead of folding the variants into one merged
    /// object.
    #[test]
    fn xai_chat_route_keeps_root_union_of_object_branches() {
        let schema = json!({
            "oneOf": [
                {
                    "type": "object",
                    "properties": {
                        "kind": {"const": "email"},
                        "address": {"type": "string"}
                    },
                    "required": ["kind", "address"]
                },
                {
                    "type": "object",
                    "properties": {
                        "kind": {"const": "sms"},
                        "phone": {"type": "string"}
                    },
                    "required": ["kind", "phone"]
                }
            ]
        });

        let (parameters, constraint_note) = projected_parameters(project_tool_schema(
            RouteToolProjection::XaiChat {
                strict_honored: true,
            },
            &schema,
            None,
        ));

        assert_eq!(
            parameters, schema,
            "a clean union must pass through verbatim"
        );
        let branches = parameters["oneOf"].as_array().expect("root oneOf intact");
        assert_eq!(branches.len(), 2, "both object variants must survive");
        assert_eq!(branches[0]["required"], json!(["kind", "address"]));
        assert_eq!(branches[1]["required"], json!(["kind", "phone"]));
        assert_eq!(
            parameters.get("type"),
            None,
            "the root must not gain a forced object type"
        );
        assert_eq!(
            parameters.get("properties"),
            None,
            "branch properties must not be merged into the root"
        );
        assert_eq!(constraint_note, None);
    }

    /// A root union with a non-object branch is not a documented-good xAI
    /// root: it keeps the Responses-style sanitization.
    #[test]
    fn xai_chat_route_flattens_root_union_with_a_non_object_branch() {
        let schema = json!({
            "oneOf": [
                {
                    "type": "object",
                    "properties": {"path": {"type": "string"}},
                    "required": ["path"]
                },
                {"type": "string"}
            ]
        });

        let (parameters, _) = projected_parameters(project_tool_schema(
            RouteToolProjection::XaiChat {
                strict_honored: true,
            },
            &schema,
            None,
        ));

        assert_eq!(parameters["type"], "object");
        assert!(
            parameters.get("oneOf").is_none(),
            "a mixed union must still be flattened: {parameters}"
        );
        assert!(parameters["properties"].get("path").is_some());
    }

    /// A union whose object branches would have their `required` groups
    /// pruned by the shared pass (bare typed objects) must not pass
    /// through: gutted branches make an exactly-one union unsatisfiable.
    /// The flattening fallback keeps the disclosed constraint note.
    #[test]
    fn xai_chat_route_flattens_union_whose_branch_required_would_be_pruned() {
        let schema = json!({
            "oneOf": [
                {"type": "object", "required": ["patch"]},
                {"type": "object", "required": ["changes"]}
            ]
        });

        let (parameters, constraint_note) = projected_parameters(project_tool_schema(
            RouteToolProjection::XaiChat {
                strict_honored: true,
            },
            &schema,
            None,
        ));

        assert_eq!(parameters["type"], "object");
        assert!(
            parameters.get("oneOf").is_none(),
            "a union heading for gutted branches must take the flattening fallback: {parameters}"
        );
        assert_eq!(
            constraint_note.as_deref(),
            Some("Exactly one of these parameter groups must be provided: `changes` | `patch`.")
        );
    }

    /// Guard against over-broad gating: the Anthropic lane (`Relaxed`) and
    /// the Responses lane (`RelaxedNonStrict`) still flatten the identical
    /// root union of object branches.
    #[test]
    fn relaxed_and_responses_routes_still_flatten_root_union_of_object_branches() {
        let schema = json!({
            "oneOf": [
                {
                    "type": "object",
                    "properties": {
                        "kind": {"const": "email"},
                        "address": {"type": "string"}
                    },
                    "required": ["kind", "address"]
                },
                {
                    "type": "object",
                    "properties": {
                        "kind": {"const": "sms"},
                        "phone": {"type": "string"}
                    },
                    "required": ["kind", "phone"]
                }
            ]
        });

        for route in [
            RouteToolProjection::Relaxed {
                strict_honored: true,
            },
            RouteToolProjection::RelaxedNonStrict,
        ] {
            let (parameters, _) = projected_parameters(project_tool_schema(route, &schema, None));
            assert_eq!(parameters["type"], "object", "{route:?}");
            assert!(
                parameters.get("oneOf").is_none(),
                "{route:?} must keep flattening a root union: {parameters}"
            );
            assert!(parameters["properties"].get("kind").is_some());
            assert!(parameters["properties"].get("address").is_some());
            assert!(parameters["properties"].get("phone").is_some());
        }
    }
}
