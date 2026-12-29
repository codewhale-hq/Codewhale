use super::LlmError;
use codewhale_localization::{Locale, MessageId, tr};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KnownToolsUnsupported;

impl std::fmt::Display for KnownToolsUnsupported {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("The selected provider offering does not support tool calls")
    }
}

impl std::error::Error for KnownToolsUnsupported {}

const SUBJECTS: &[&str] = &[
    "tools",
    "tool use",
    "tool_use",
    "tool call",
    "tool calls",
    "tool calling",
    "function calling",
    "function calls",
];

const UNAVAILABLE: &[&str] = &[
    " is not supported",
    " are not supported",
    " is not enabled",
    " are not enabled",
    " is not available",
    " are not available",
    " is unsupported",
    " are unsupported",
];

const MODEL_NAMES: &[&str] = &[
    "this model",
    "the model",
    "the selected model",
    "the requested model",
    "model ",
    "models/",
];

const OTHER_CAUSES: &[&str] = &[
    "schema",
    "oneof",
    "anyof",
    "allof",
    "tool_choice",
    "reasoning_effort",
    " when ",
    " unless ",
];

pub fn withheld_body(notice: &str, status: u16, raw: &str) -> String {
    let message = super::extract_json_error_message(raw);
    if matches!(status, 400 | 404 | 422)
        && says_tools_unsupported(message.as_deref().unwrap_or(raw), "")
    {
        format!("{notice}: tool use is not supported")
    } else {
        notice.to_string()
    }
}

pub fn lead_with_next_step(
    detail: String,
    error: &anyhow::Error,
    model: &str,
    locale: Locale,
) -> String {
    let known = error.downcast_ref::<KnownToolsUnsupported>().is_some();
    if !known && !provider_rejected_tools(error, model) {
        return detail;
    }
    let lead = tr(locale, MessageId::ModelCannotUseTools).replace("{model}", model);
    if known {
        lead
    } else {
        format!("{lead}\n{detail}")
    }
}

fn provider_rejected_tools(error: &anyhow::Error, model: &str) -> bool {
    let message = match error.downcast_ref::<LlmError>() {
        Some(LlmError::InvalidRequest {
            status: 400 | 404,
            message,
        }) => message,
        Some(LlmError::ModelError(message)) => message,
        Some(LlmError::Other(message)) if message.starts_with("HTTP 422: ") => message,
        _ => return false,
    };
    says_tools_unsupported(message, model)
}

fn says_tools_unsupported(message: &str, model: &str) -> bool {
    let text = normalize(message);
    if let Some((_, listed)) = text.split_once("does not support parameters: [")
        && let Some((names, _)) = listed.split_once(']')
        && names.split(',').any(|name| name.trim() == "tools")
    {
        return true;
    }
    if OTHER_CAUSES.iter().any(|cause| text.contains(cause)) {
        return false;
    }
    if text.contains("no endpoints found that support tool use") {
        return true;
    }
    let model = normalize(model);
    SUBJECTS.iter().any(|subject| {
        let refused = ["does not support ", "do not support "].iter().any(|verb| {
            let phrase = format!("{verb}{subject}");
            text.match_indices(&phrase)
                .any(|(at, _)| ends_or_names_model(&text[at + phrase.len()..], &model))
        });
        refused
            || text.match_indices(subject).any(|(at, _)| {
                starts_clause(&text[..at])
                    && UNAVAILABLE.iter().any(|state| {
                        text[at + subject.len()..]
                            .strip_prefix(state)
                            .is_some_and(|rest| ends_or_names_model(rest, &model))
                    })
            })
    })
}

fn normalize(message: &str) -> String {
    message
        .to_lowercase()
        .replace('\u{2019}', "'")
        .replace("doesn't", "does not")
        .replace("don't", "do not")
        .replace("isn't", "is not")
        .replace("aren't", "are not")
        .replace(['`', '\'', '"'], "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn starts_clause(before: &str) -> bool {
    let before = before.strip_suffix("the ").unwrap_or(before);
    before.is_empty()
        || before.ends_with(". ")
        || before.ends_with("; ")
        || before.ends_with(": ")
        || before.ends_with([':', '(', '{'])
}

fn ends_or_names_model(rest: &str, model: &str) -> bool {
    if rest.is_empty() || rest.starts_with([',', ';', '!', ')', ']', '}']) {
        return true;
    }
    if let Some(after) = rest.strip_prefix('.') {
        return after.is_empty() || after.starts_with([' ', ',', ')', ']', '}']);
    }
    let Some(rest) = rest.strip_prefix(' ') else {
        return false;
    };
    rest.starts_with('(')
        || rest.starts_with("in streaming mode")
        || ["with ", "for ", "in ", "by ", "on "].iter().any(|word| {
            rest.strip_prefix(word).is_some_and(|named| {
                MODEL_NAMES.iter().any(|name| named.starts_with(name))
                    || (!model.is_empty() && named.starts_with(model))
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODEL: &str = "gemma3:latest";
    const LEAD: &str = "gemma3:latest can't use tools, and Codewhale needs them for this. \
        Choose another model with /model.";

    fn shown(error: anyhow::Error) -> String {
        let detail = codewhale_config::persistence::redact_secrets(&format!("{error:#}"));
        lead_with_next_step(detail, &error, MODEL, Locale::En)
    }

    fn rejection(status: u16, body: &str) -> anyhow::Error {
        let safe = super::super::sanitize_http_error_body(None, status, body);
        anyhow::Error::new(LlmError::from_http_response(status, &safe))
            .context("Chat API request failed")
    }

    #[test]
    fn a_model_known_to_lack_tools_gets_only_the_plain_message() {
        let error = anyhow::Error::new(KnownToolsUnsupported).context("Chat API request failed");
        assert_eq!(shown(error), LEAD);
    }

    #[test]
    fn a_provider_tool_rejection_leads_with_the_next_step_and_keeps_redacted_detail() {
        for (status, message) in [
            (
                400,
                "registry.ollama.ai/library/gemma3:latest does not support tools",
            ),
            (
                400,
                "Function calling is not enabled for models/gemma-3-27b-it",
            ),
            (
                400,
                "Unsupported parameter: 'tools' is not supported with this model.",
            ),
            (400, "`tool calling` is not supported with this model"),
            (
                400,
                "This model doesn't support tool use in streaming mode.",
            ),
            (400, "The tool call is not supported."),
            (
                400,
                "x does not support parameters: ['tools', 'tool_choice'], for model=y",
            ),
            (
                404,
                "No endpoints found that support tool use. To learn more, visit the docs",
            ),
            (404, "The model gemma3 does not support tools"),
            (422, "Tools are not supported for gemma3:latest"),
        ] {
            let body = serde_json::json!({ "error": { "message": message } }).to_string();
            let text = shown(rejection(status, &body));
            let (lead, detail) = text.split_once('\n').unwrap_or_else(|| panic!("{text}"));
            assert_eq!(lead, LEAD, "{message}");
            assert!(detail.contains(message), "{detail}");
        }

        let text = shown(rejection(
            400,
            "gemma3 does not support tools; api_key=fixture-credential-value",
        ));
        assert!(text.starts_with(LEAD), "{text}");
        assert!(!text.contains("fixture-credential-value"), "{text}");
    }

    #[test]
    fn other_rejections_keep_their_own_words() {
        for (status, message) in [
            (400, "max_tokens must be at most 8192"),
            (
                400,
                "Invalid schema for function 'read_file': 'oneOf' is not permitted",
            ),
            (
                400,
                "tools.0.custom.input_schema: input_schema does not support oneOf, allOf, or anyOf at the top level",
            ),
            (
                400,
                "tools.3: JSON schema does not support tools. Remove it",
            ),
            (400, "This model does not support tool_choice"),
            (400, "Parallel tool calls are not supported with this model"),
            (400, "Hosted tools are not supported with this model"),
            (400, "This model does not support tools with strict mode"),
            (
                400,
                "messages[1].tool_calls is not supported with this model",
            ),
            (
                400,
                "Function tools with reasoning_effort are not supported for this model in /v1/chat/completions",
            ),
            (400, "Tool names must match ^[a-zA-Z0-9_-]+$"),
            (404, "The model gemma3 was not found"),
            (500, "gemma3 does not support tools"),
        ] {
            let error = rejection(status, message);
            let original = format!("{error:#}");
            assert_eq!(shown(error), original, "{message}");
        }
    }

    #[test]
    fn a_withheld_body_says_why_without_repeating_the_provider() {
        let notice = "Codewhale account model request failed";
        let withheld = withheld_body(
            notice,
            400,
            r#"{"error":{"message":"private-upstream-name does not support tools"}}"#,
        );
        assert_eq!(withheld, format!("{notice}: tool use is not supported"));
        let error = anyhow::Error::new(LlmError::from_http_response(400, &withheld));
        assert!(shown(error).starts_with(LEAD));

        for (status, raw) in [
            (
                400,
                r#"{"error":{"message":"private-upstream-name is busy"}}"#,
            ),
            (
                500,
                r#"{"error":{"message":"private-upstream-name does not support tools"}}"#,
            ),
        ] {
            assert_eq!(withheld_body(notice, status, raw), notice);
        }
    }

    #[test]
    fn the_message_follows_the_chosen_language() {
        for locale in Locale::shipped() {
            let text = lead_with_next_step(
                String::new(),
                &anyhow::Error::new(KnownToolsUnsupported),
                MODEL,
                *locale,
            );
            assert!(text.contains(MODEL) && text.contains("/model"), "{text}");
            assert_eq!(*locale == Locale::En, text == LEAD, "{}", locale.tag());
        }
    }
}
