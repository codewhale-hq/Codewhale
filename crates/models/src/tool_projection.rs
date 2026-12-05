use serde_json::Value;

use crate::schema_sanitize::{
    KimiParameterSchemaError, sanitize_for_kimi_parameters, sanitize_for_responses,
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
    Exact { strict_honored: bool },
    Relaxed { strict_honored: bool },
    RelaxedNonStrict,
    Mfjs { strict_honored: bool },
    AnthropicVerbatim { strict_honored: bool },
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
        RouteToolProjection::Relaxed { strict_honored } => {
            let mut parameters = input_schema.clone();
            let constraint_note = sanitize_for_responses(&mut parameters);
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
        // Anthropic-compatible Messages gateways document `input_schema` as a
        // plain JSON Schema object, so non-strict schemas ship exactly as
        // declared: no Responses-style root flatten and no registry
        // normalization. A provider that cannot honor a root union surfaces
        // its own provider error instead of receiving a silently altered
        // contract — through relays that error can arrive wrapped and name
        // neither the tool nor the keyword. Strict intent is not verbatim:
        // `strict: true` is claimed only together with the same
        // [`sanitize_for_strict`] repair the [`RouteToolProjection::Relaxed`]
        // arm applies, so a strict validator receives the subset it
        // enforces. The first-party api.anthropic.com lane keeps the
        // [`RouteToolProjection::Relaxed`] narrowing because that validator
        // rejects root `oneOf`/`anyOf`/`allOf`.
        RouteToolProjection::AnthropicVerbatim { strict_honored } => {
            let strict_shape = strict_intent == Some(true)
                && strict_honored
                && strict_schema_supported(input_schema);
            let mut parameters = input_schema.clone();
            if strict_shape {
                sanitize_for_strict(&mut parameters);
            }
            let strict = if strict_shape {
                Some(true)
            } else {
                non_strict_flag(strict_intent, strict_honored)
            };
            projected(input_schema, strict_intent, parameters, strict, None)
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

    fn root_union_schema() -> Value {
        json!({
            "oneOf": [
                {
                    "type": "object",
                    "properties": {"patch": {"type": "string"}},
                    "required": ["patch"]
                },
                {
                    "type": "object",
                    "properties": {
                        "changes": {"type": "array", "items": {"type": "string"}}
                    },
                    "required": ["changes"]
                }
            ]
        })
    }

    #[test]
    fn anthropic_compatible_gateways_ship_input_schema_verbatim() {
        // Anthropic-compatible gateways (DeepSeek-Anthropic, custom
        // `wire="anthropic"` relays) document `input_schema` as a plain JSON
        // Schema object, so the projection must not run the Responses-style
        // root flatten: the union ships as declared and no constraint note
        // is synthesized.
        let schema = root_union_schema();
        let projected = project_tool_schema(
            RouteToolProjection::AnthropicVerbatim {
                strict_honored: true,
            },
            &schema,
            None,
        );
        let ToolSchemaProjection::Exact {
            parameters,
            strict,
            constraint_note,
        } = projected
        else {
            panic!("expected an exact projection, got {projected:?}");
        };
        assert_eq!(parameters, schema, "the root union must pass through");
        assert_eq!(strict, None);
        assert_eq!(constraint_note, None);

        // A bare object is a shape the shared registry sanitizer would
        // mutate (properties injection), so byte identity proves the
        // verbatim arm runs no normalization at all.
        let projected = project_tool_schema(
            RouteToolProjection::AnthropicVerbatim {
                strict_honored: true,
            },
            &json!({"type": "object"}),
            None,
        );
        let ToolSchemaProjection::Exact { parameters, .. } = projected else {
            panic!("expected an exact projection, got {projected:?}");
        };
        assert_eq!(parameters, json!({"type": "object"}));
    }

    #[test]
    fn anthropic_verbatim_repairs_strict_intent_schemas_into_the_strict_subset() {
        // `strict: true` is only claimed together with the same repair the
        // flatten lane applies: the schema is rewritten into the strict
        // subset (every property required, optional ones nullable, objects
        // closed). Verbatim shipping is for non-strict schemas only —
        // shipping a declared schema unrepaired beside `strict: true` would
        // hand the gateway's strict validator a shape it rejects.
        let schema = json!({
            "type": "object",
            "properties": {
                "path": {"type": "string"},
                "content": {"type": "string"}
            },
            "required": ["path"]
        });
        let projected = project_tool_schema(
            RouteToolProjection::AnthropicVerbatim {
                strict_honored: true,
            },
            &schema,
            Some(true),
        );
        let ToolSchemaProjection::Relaxed {
            parameters,
            strict,
            constraint_note,
        } = projected
        else {
            panic!("expected a relaxed projection, got {projected:?}");
        };
        assert_eq!(parameters["required"], json!(["content", "path"]));
        assert_eq!(parameters["properties"]["content"]["nullable"], true);
        assert!(parameters["properties"]["path"].get("nullable").is_none());
        assert_eq!(parameters["additionalProperties"], false);
        assert_eq!(strict, Some(true));
        assert_eq!(constraint_note, None);

        // A schema already inside the strict subset needs no repair and
        // ships byte-identically with the flag.
        let strict_schema = json!({
            "type": "object",
            "properties": {"path": {"type": "string"}},
            "required": ["path"],
            "additionalProperties": false
        });
        let projected = project_tool_schema(
            RouteToolProjection::AnthropicVerbatim {
                strict_honored: true,
            },
            &strict_schema,
            Some(true),
        );
        let ToolSchemaProjection::Exact {
            parameters,
            strict,
            constraint_note,
        } = projected
        else {
            panic!("expected an exact projection, got {projected:?}");
        };
        assert_eq!(parameters, strict_schema, "no repair may touch it");
        assert_eq!(strict, Some(true));
        assert_eq!(constraint_note, None);

        // A root union is not strictly representable, so no strict flag is
        // claimed for it — while the union still ships verbatim.
        let schema = root_union_schema();
        let projected = project_tool_schema(
            RouteToolProjection::AnthropicVerbatim {
                strict_honored: true,
            },
            &schema,
            Some(true),
        );
        let ToolSchemaProjection::Relaxed {
            parameters, strict, ..
        } = projected
        else {
            panic!("expected a relaxed projection, got {projected:?}");
        };
        assert_eq!(parameters, schema);
        assert_eq!(strict, None);
    }

    #[test]
    fn first_party_anthropic_relaxed_projection_still_narrows_root_compositions() {
        // The recorded api.anthropic.com rejection ("input_schema does not
        // support oneOf, allOf, or anyOf at the top level") keeps the
        // Responses-style root flatten on that lane: the union is removed,
        // branch properties merge into the root, and the dropped
        // exactly-one constraint is surfaced as a note.
        let schema = root_union_schema();
        let projected = project_tool_schema(
            RouteToolProjection::Relaxed {
                strict_honored: true,
            },
            &schema,
            None,
        );
        let ToolSchemaProjection::Relaxed {
            parameters,
            strict,
            constraint_note,
        } = projected
        else {
            panic!("expected a relaxed projection, got {projected:?}");
        };
        assert!(
            parameters.get("oneOf").is_none(),
            "the recorded root keyword must be narrowed: {parameters}"
        );
        assert_eq!(
            parameters["type"], "object",
            "the flatten restores the object floor: {parameters}"
        );
        assert_eq!(
            parameters["properties"]["patch"],
            json!({"type": "string"}),
            "branch properties merge into the root: {parameters}"
        );
        assert_eq!(
            constraint_note.as_deref(),
            Some(
                "Exactly one of these parameter groups must be provided: \
                 `changes` | `patch`."
            )
        );
        assert_eq!(strict, None);
    }

    #[test]
    fn non_composition_schemas_ship_unchanged_on_both_anthropic_projection_kinds() {
        let schema = json!({
            "type": "object",
            "properties": {
                "path": {"type": "string"},
                "content": {"type": "string"}
            },
            "required": ["path"],
            "additionalProperties": false
        });
        for route in [
            RouteToolProjection::Relaxed {
                strict_honored: true,
            },
            RouteToolProjection::AnthropicVerbatim {
                strict_honored: true,
            },
        ] {
            let projected = project_tool_schema(route, &schema, None);
            let ToolSchemaProjection::Exact { parameters, .. } = projected else {
                panic!("expected an exact projection for {route:?}, got {projected:?}");
            };
            assert_eq!(
                parameters, schema,
                "a non-composition schema must ship as declared on {route:?}"
            );
        }
    }
}
