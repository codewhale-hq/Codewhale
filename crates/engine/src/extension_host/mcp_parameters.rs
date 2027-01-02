use super::mcp_name_header;
use crate::mcp::McpTool;
use anyhow::{Context, Result, ensure};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

const MAX_PARAMETER_HEADERS: usize = 64;
const MAX_HEADER_BYTES: usize = 8192;
const MAX_PARAMETER_BYTES: usize = 32768;

#[derive(Default)]
pub(super) struct ToolHeaders(HashMap<String, Declarations>);

type Declarations = HashMap<HeaderName, Parameter>;

struct Parameter {
    path: Vec<Arc<str>>,
    kind: Kind,
}

enum Kind {
    String,
    Boolean,
    Integer,
}

impl ToolHeaders {
    pub(super) fn admit(tools: &mut Vec<McpTool>) -> Self {
        let mut counts = HashMap::<String, usize>::new();
        for tool in tools.iter() {
            *counts.entry(tool.name.clone()).or_default() += 1;
        }
        let mut admitted = HashMap::new();
        tools.retain(|tool| {
            let Some(declarations) = declarations(&tool.input_schema) else {
                return false;
            };
            if !declarations.is_empty() {
                if counts[&tool.name] != 1 {
                    return false;
                }
                admitted.insert(tool.name.clone(), declarations);
            }
            true
        });
        Self(admitted)
    }

    pub(super) fn for_call(&self, params: &Value) -> Result<HeaderMap> {
        let mut headers = HeaderMap::new();
        let Some(fields) = params["name"].as_str().and_then(|name| self.0.get(name)) else {
            return Ok(headers);
        };
        let mut size = 0;
        for (name, field) in fields {
            let Some(value) = field
                .path
                .iter()
                .try_fold(&params["arguments"], |at, key| at.get(key.as_ref()))
            else {
                continue;
            };
            let plain = match (&field.kind, value) {
                (_, Value::Null) => continue,
                (Kind::String, Value::String(value)) => {
                    ensure!(
                        value.len() <= MAX_HEADER_BYTES,
                        "MCP parameter header exceeds bound"
                    );
                    mcp_name_header(value)
                }
                (Kind::Boolean, Value::Bool(value)) => value.to_string(),
                (Kind::Integer, Value::Number(value)) if value.is_i64() || value.is_u64() => {
                    value.to_string()
                }
                _ => continue,
            };
            size += name.as_str().len() + plain.len() + 4;
            ensure!(
                plain.len() <= MAX_HEADER_BYTES && size <= MAX_PARAMETER_BYTES,
                "MCP parameter headers exceed bound"
            );
            let mut header =
                HeaderValue::from_str(&plain).context("invalid MCP parameter header")?;
            header.set_sensitive(true);
            headers.insert(name.clone(), header);
        }
        Ok(headers)
    }
}

fn declarations(schema: &Value) -> Option<Declarations> {
    let mut fields = HashMap::new();
    scan(schema, true, &mut Vec::new(), &mut fields)?;
    Some(fields)
}

fn scan(
    schema: &Value,
    reachable: bool,
    path: &mut Vec<Arc<str>>,
    fields: &mut Declarations,
) -> Option<()> {
    let Some(schema) = schema.as_object() else {
        return Some(());
    };
    if let Some(annotation) = schema.get("x-mcp-header") {
        let suffix = annotation.as_str()?;
        if !reachable
            || path.is_empty()
            || suffix.is_empty()
            || suffix.len() > 256
            || fields.len() >= MAX_PARAMETER_HEADERS
        {
            return None;
        }
        let name = HeaderName::from_bytes(format!("mcp-param-{suffix}").as_bytes()).ok()?;
        let kind = match schema.get("type")?.as_str()? {
            "string" => Kind::String,
            "boolean" => Kind::Boolean,
            "integer" => Kind::Integer,
            _ => return None,
        };
        if fields
            .insert(
                name,
                Parameter {
                    path: path.clone(),
                    kind,
                },
            )
            .is_some()
        {
            return None;
        }
    }
    for (key, value) in schema {
        match key.as_str() {
            "properties" => {
                if let Some(properties) = value.as_object() {
                    for (key, child) in properties {
                        path.push(Arc::from(key.as_str()));
                        scan(child, reachable, path, fields)?;
                        path.pop();
                    }
                }
            }
            "$defs" | "definitions" | "dependentSchemas" | "patternProperties" | "dependencies" => {
                if let Some(children) = value.as_object() {
                    for child in children.values() {
                        scan(child, false, path, fields)?;
                    }
                }
            }
            "items"
            | "prefixItems"
            | "contains"
            | "additionalItems"
            | "additionalProperties"
            | "unevaluatedItems"
            | "unevaluatedProperties"
            | "propertyNames"
            | "oneOf"
            | "anyOf"
            | "allOf"
            | "not"
            | "if"
            | "then"
            | "else" => {
                if let Some(children) = value.as_array() {
                    for child in children {
                        scan(child, false, path, fields)?;
                    }
                } else {
                    scan(value, false, path, fields)?;
                }
            }
            _ => {}
        }
    }
    Some(())
}
