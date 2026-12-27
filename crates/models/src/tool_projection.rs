use serde_json::Value;

use crate::schema_sanitize::{
    KimiParameterSchemaError, drop_dependent_keywords, project_mfjs_supported_constraints,
    root_union_branches_keep_required, root_union_is_all_objects, sanitize,
    sanitize_for_kimi_parameters, sanitize_for_responses, sanitize_for_strict,
    strict_schema_supported,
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
    AnthropicVerbatim {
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
                if let Err(reason) = project_mfjs_supported_constraints(&mut parameters) {
                    return ToolSchemaProjection::Omitted { reason };
                }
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
            Some(
                "Exactly one of these parameter groups must be provided: `changes` | `patch`. Parameter constraint: object schema without declared `properties` requires field(s) `patch`, `changes`."
            )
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

    #[test]
    fn mfjs_projection_translates_off_contract_keywords_only_on_the_mfjs_route() {
        let schema = json!({
            "$id": "urn:private-schema-id",
            "title": "Lookup arguments",
            "type": "object",
            "properties": {
                "query": {"type": "string", "minLength": 1, "maxLength": 64},
                "limit": {"type": "integer", "minimum": 1, "maximum": 10},
                "names": {
                    "type": "array",
                    "items": {"type": "string"},
                    "minItems": 1,
                    "maxItems": 3
                }
            },
            "required": ["query"]
        });
        let original_bytes = serde_json::to_vec(&schema).unwrap();

        for route in [
            RouteToolProjection::Exact {
                strict_honored: true,
            },
            RouteToolProjection::Relaxed {
                strict_honored: true,
            },
            RouteToolProjection::RelaxedNonStrict,
            RouteToolProjection::AnthropicVerbatim {
                strict_honored: true,
            },
            RouteToolProjection::XaiChat {
                strict_honored: true,
            },
        ] {
            let (parameters, constraint_note) =
                projected_parameters(project_tool_schema(route, &schema, None));
            assert_eq!(parameters, schema, "{route:?} must not alter the schema");
            assert_eq!(
                serde_json::to_vec(&parameters).unwrap(),
                original_bytes,
                "{route:?} wire JSON must stay byte-identical"
            );
            assert_eq!(constraint_note, None, "{route:?}");
        }

        let (parameters, constraint_note) = projected_parameters(project_tool_schema(
            RouteToolProjection::Mfjs {
                strict_honored: true,
            },
            &schema,
            None,
        ));
        assert_ne!(parameters, schema);
        assert_eq!(constraint_note, None);
        assert!(parameters.get("$id").is_none());
        assert_eq!(parameters["description"], "Lookup arguments");
        assert_eq!(
            parameters["properties"]["query"]["description"],
            "String length must be between 1 and 64."
        );
        assert_eq!(
            parameters["properties"]["limit"]["description"],
            "Value must be between 1 and 10."
        );
        assert_eq!(
            parameters["properties"]["names"]["description"],
            "Array length must be between 1 and 3."
        );
        crate::schema_sanitize::validate_mfjs_parameters(&parameters).unwrap();
    }

    #[test]
    fn mfjs_route_omits_schemas_with_unprojectable_keywords_for_the_warning_channel() {
        for schema in [
            json!({
                "type": "object",
                "properties": {
                    "query": {"type": "string", "pattern": "^private-regex$"}
                }
            }),
            json!({
                "type": "object",
                "properties": {
                    "value": {"type": "integer", "minLength": 1}
                }
            }),
        ] {
            match project_tool_schema(
                RouteToolProjection::Mfjs {
                    strict_honored: true,
                },
                &schema,
                None,
            ) {
                ToolSchemaProjection::Omitted { reason } => {
                    assert_eq!(reason, KimiParameterSchemaError::UnsupportedKeyword);
                }
                other => panic!("expected an omitted unmappable tool, got {other:?}"),
            }
        }
    }

    #[test]
    fn mfjs_strict_projection_preserves_string_bounds_as_descriptions() {
        let schema = json!({
            "type": "object",
            "properties": {
                "query": {"type": "string", "minLength": 1, "maxLength": 64},
                "note": {"type": "string", "description": "Note."}
            },
            "required": ["query"]
        });
        let (parameters, _) = projected_parameters(project_tool_schema(
            RouteToolProjection::Mfjs {
                strict_honored: true,
            },
            &schema,
            Some(true),
        ));
        assert_eq!(
            parameters["properties"]["query"]["description"],
            "String length must be between 1 and 64."
        );
        assert!(parameters["properties"]["query"].get("minLength").is_none());
        assert_eq!(parameters["additionalProperties"], false);
        assert_eq!(parameters["required"], json!(["note", "query"]));
        crate::schema_sanitize::validate_mfjs_parameters(&parameters).unwrap();
    }
}
