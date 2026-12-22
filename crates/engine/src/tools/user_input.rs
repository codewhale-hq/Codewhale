//! Tool and types for requesting user input via the TUI.

use super::spec::{
    ApprovalRequirement, ToolCapability, ToolContext, ToolError, ToolResult, ToolSpec,
};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashSet, VecDeque};
use std::sync::{LazyLock, Mutex, PoisonError};

/// Default ceiling on `request_user_input.questions` (#5949). Raised from the
/// former hard-coded 3 so research/planning turns that need four or more
/// clarifications are not rejected outright.
pub const DEFAULT_MAX_QUESTIONS: usize = 6;
/// Default ceiling on options per question.
pub const DEFAULT_MAX_OPTIONS: usize = 4;
/// Inclusive bounds a configured `user_input_max_questions` is clamped into.
pub const MIN_CONFIGURABLE_QUESTIONS: usize = 1;
pub const MAX_CONFIGURABLE_QUESTIONS: usize = 10;
/// Inclusive bounds a configured `user_input_max_options` is clamped into.
/// The floor is 2 because a one-option question is not a choice.
pub const MIN_CONFIGURABLE_OPTIONS: usize = 2;
pub const MAX_CONFIGURABLE_OPTIONS: usize = 10;

/// Config key naming used in both the clamp WARN and the rejection message, so
/// a model that hits the ceiling is told exactly where to raise it.
pub const MAX_QUESTIONS_KEY: &str = "[tools] user_input_max_questions";
pub const MAX_OPTIONS_KEY: &str = "[tools] user_input_max_options";

const DECLINE_LABEL: &str = "Not now";
const DESKTOP_OFFERS: &str = " \
When a requested task needs a service that is not connected, you may offer to connect it, as the \
only question in the call. Use id connect:<catalog-id>, for example connect:github (read-only), \
connect:linear, connect:notion, connect:figma or connect:sentry, and exactly the two option labels \
Connected and Not now. For plugin review use id plugin:<marketplace-id> with labels Enabled and \
Not now. Never offer computer-use; the person turns it on in Settings. Explain why in question. \
Never ask for credentials. After approval search tools by service ID or server name, then continue only \
with the access actually granted. Not now settles that service or plugin for this session: carry \
on without it, and if the person asks for it later, point them to Connectors or Plugins.";

const MAX_DECLINED_OFFERS: usize = 4096;

#[derive(Default)]
struct DeclinedOffers(VecDeque<(String, String)>);

impl DeclinedOffers {
    fn contains(&self, session: &str, offer: &str) -> bool {
        self.0
            .iter()
            .rev()
            .any(|(s, key)| s == session && key == offer)
    }

    fn remember(&mut self, session: &str, offer: String) {
        if self.contains(session, &offer) {
            return;
        }
        if self.0.len() == MAX_DECLINED_OFFERS {
            self.0.pop_front();
        }
        self.0.push_back((session.to_owned(), offer));
    }
}

static DECLINED_OFFERS: LazyLock<Mutex<DeclinedOffers>> =
    LazyLock::new(|| Mutex::new(DeclinedOffers::default()));

pub(crate) fn desktop_host() -> bool {
    std::env::var("CODEWHALE_DESKTOP_CONNECTORS").as_deref() == Ok("1")
}

fn offers_allowed() -> bool {
    codewhale_runtime::settings::Settings::load_read_only()
        .is_ok_and(|settings| settings.load_error.is_none() && settings.contextual_tips)
}

pub(crate) fn offer_is_settled(session: &str, input: &Value) -> bool {
    desktop_host()
        && UserInputRequest::from_value_with_limits(input, UserInputLimits::default())
            .is_ok_and(|request| request.settled_offer(session).is_some())
}

/// Effective `request_user_input` payload ceilings for one session.
///
/// Resolved once from `[tools]` in config.toml (see
/// [`UserInputLimits::from_config`]) and carried to the three
/// places that must agree: the validator, the tool's JSON schema, and its
/// model-visible description.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UserInputLimits {
    pub max_questions: usize,
    pub max_options: usize,
}

impl Default for UserInputLimits {
    fn default() -> Self {
        Self {
            max_questions: DEFAULT_MAX_QUESTIONS,
            max_options: DEFAULT_MAX_OPTIONS,
        }
    }
}

impl UserInputLimits {
    /// Effective `request_user_input` payload ceilings for this session
    /// (#5949). Resolved once per engine build; out-of-range `[tools]` values
    /// clamp with a single warning naming the key and the value used.
    #[must_use]
    pub fn from_config(config: &codewhale_runtime::config::Config) -> Self {
        let tools = config.tools.as_ref();
        Self::from_config_values(
            tools.and_then(|t| t.user_input_max_questions),
            tools.and_then(|t| t.user_input_max_options),
        )
    }

    /// Resolve raw `[tools]` values, clamping each into its supported range.
    /// An out-of-range value is honoured as far as it can be rather than
    /// failing the load, and says so once with the key and the value used.
    #[must_use]
    pub fn from_config_values(max_questions: Option<u32>, max_options: Option<u32>) -> Self {
        Self {
            max_questions: clamp_with_warn(
                max_questions,
                DEFAULT_MAX_QUESTIONS,
                MIN_CONFIGURABLE_QUESTIONS,
                MAX_CONFIGURABLE_QUESTIONS,
                MAX_QUESTIONS_KEY,
            ),
            max_options: clamp_with_warn(
                max_options,
                DEFAULT_MAX_OPTIONS,
                MIN_CONFIGURABLE_OPTIONS,
                MAX_CONFIGURABLE_OPTIONS,
                MAX_OPTIONS_KEY,
            ),
        }
    }
}

fn clamp_with_warn(raw: Option<u32>, default: usize, min: usize, max: usize, key: &str) -> usize {
    let Some(raw) = raw else {
        return default;
    };
    let raw = raw as usize;
    let clamped = raw.clamp(min, max);
    if clamped != raw {
        tracing::warn!(
            "`{key}` = {raw} is outside the supported range {min}..={max}; using {clamped}"
        );
    }
    clamped
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct UserInputOption {
    pub label: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum UserInputIntent {
    PlanReview {
        approve: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        call_id: Option<String>,
    },
    #[serde(skip_deserializing)]
    #[cfg_attr(test, schemars(skip))]
    PurgePreview { preview: crate::purge::PurgePreview },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct UserInputQuestion {
    #[serde(default)]
    pub header: String,
    pub id: String,
    pub question: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent: Option<UserInputIntent>,
    #[serde(default)]
    pub options: Vec<UserInputOption>,
    /// When `true`, the modal offers a free-text "Other" response in addition
    /// to the fixed options. Defaults to `false` for backwards compatibility
    /// (older payloads omitting the field get the previous behavior).
    #[serde(default)]
    pub allow_free_text: bool,
    /// When `true`, the user may select more than one option before confirming.
    #[serde(default)]
    pub multi_select: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct UserInputRequest {
    #[serde(default)]
    pub require_typed_answers: bool,
    pub questions: Vec<UserInputQuestion>,
}

enum UserInputMode {
    Model(UserInputLimits),
    Plugin,
}

impl UserInputRequest {
    /// Parse and validate against the built-in default limits. Call sites that
    /// hold a session's resolved config use [`Self::from_value_with_limits`].
    #[cfg(any(test, feature = "test-support"))]
    pub fn from_value(value: &Value) -> Result<Self, ToolError> {
        Self::from_value_with_limits(value, UserInputLimits::default())
    }

    pub fn from_value_with_limits(
        value: &Value,
        limits: UserInputLimits,
    ) -> Result<Self, ToolError> {
        let request: UserInputRequest = serde_json::from_value(value.clone()).map_err(|e| {
            ToolError::invalid_input(format!("Invalid request_user_input payload: {e}"))
        })?;
        Self::from_questions(request.questions, UserInputMode::Model(limits))
    }

    pub(crate) fn for_plugin(questions: Vec<UserInputQuestion>) -> Result<Self, ToolError> {
        Self::from_questions(questions, UserInputMode::Plugin)
    }

    fn from_questions(
        questions: Vec<UserInputQuestion>,
        mode: UserInputMode,
    ) -> Result<Self, ToolError> {
        let mut request = Self {
            require_typed_answers: matches!(mode, UserInputMode::Plugin),
            questions,
        };
        match mode {
            UserInputMode::Model(limits) => request.validate_with_limits(limits)?,
            UserInputMode::Plugin => {
                for question in &mut request.questions {
                    question.allow_free_text = true;
                }
                request.validate_transport()?;
            }
        }
        Ok(request)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn validate(&self) -> Result<(), ToolError> {
        self.validate_with_limits(UserInputLimits::default())
    }

    pub fn validate_with_limits(&self, limits: UserInputLimits) -> Result<(), ToolError> {
        if self.questions.is_empty() {
            return Err(ToolError::invalid_input(
                "request_user_input.questions must be non-empty",
            ));
        }
        if self.questions.len() > limits.max_questions {
            return Err(ToolError::invalid_input(format!(
                "request_user_input.questions must contain 1 to {max} items (got {got}); \
                 ask the most important {max} now and the rest after the answers. \
                 The user can raise the ceiling with `{MAX_QUESTIONS_KEY}` in config.toml \
                 (supported range {MIN_CONFIGURABLE_QUESTIONS}..={MAX_CONFIGURABLE_QUESTIONS})",
                max = limits.max_questions,
                got = self.questions.len(),
            )));
        }
        for q in &self.questions {
            let got = q.options.len();
            if got < MIN_CONFIGURABLE_OPTIONS {
                return Err(ToolError::invalid_input(format!(
                    "request_user_input question `{id}` needs {MIN_CONFIGURABLE_OPTIONS} to {max} options (got {got}); \
                     offer at least two concrete choices, recommended first. The user can always type another answer.",
                    id = q.id,
                    max = limits.max_options,
                )));
            }
            if got > limits.max_options {
                return Err(ToolError::invalid_input(format!(
                    "request_user_input question `{id}` allows at most {max} options (got {got}); \
                     keep the strongest {max} or split it into two questions. \
                     The user can raise the ceiling with `{MAX_OPTIONS_KEY}` in config.toml \
                     (supported range {MIN_CONFIGURABLE_OPTIONS}..={MAX_CONFIGURABLE_OPTIONS})",
                    id = q.id,
                    max = limits.max_options,
                )));
            }
        }
        self.validate_transport()
    }

    pub fn validate_transport(&self) -> Result<(), ToolError> {
        if self.questions.is_empty() || self.questions.len() > MAX_CONFIGURABLE_QUESTIONS {
            return Err(ToolError::invalid_input(
                "User input must contain 1 to 10 questions",
            ));
        }
        if serde_json::to_vec(self)
            .map_err(|_| ToolError::invalid_input("Invalid user input request"))?
            .len()
            > 1024 * 1024
        {
            return Err(ToolError::invalid_input("User input request exceeds 1 MiB"));
        }
        let mut ids = HashSet::new();
        for question in &self.questions {
            if question.id.trim().is_empty()
                || question.question.trim().is_empty()
                || !ids.insert(&question.id)
            {
                return Err(ToolError::invalid_input(
                    "User input questions require unique nonempty ids and nonempty text",
                ));
            }
            if question.options.len() > 1000
                || (question.options.is_empty() && !question.allow_free_text)
            {
                return Err(ToolError::invalid_input(
                    "User input supports at most 1000 choices per question; zero choices requires free text",
                ));
            }
            let mut labels = HashSet::new();
            for option in &question.options {
                if option.label.trim().is_empty() || !labels.insert(&option.label) {
                    return Err(ToolError::invalid_input(
                        "User input choices require unique nonempty labels",
                    ));
                }
            }
            if let Some(UserInputIntent::PlanReview { approve, .. }) = &question.intent
                && (!labels.contains(approve)
                    || question
                        .detail
                        .as_ref()
                        .is_none_or(|detail| detail.trim().is_empty()))
            {
                return Err(ToolError::invalid_input(
                    "Plan review requires detail and an offered approve choice",
                ));
            }
        }
        Ok(())
    }

    fn setup_offer(&self) -> Option<(String, &UserInputQuestion)> {
        let [question] = self.questions.as_slice() else {
            return None;
        };
        let (kind, rest) = question.id.split_once(':')?;
        let accept = match kind {
            "connect" => "Connected",
            "plugin" => "Enabled",
            _ => return None,
        };
        let [first, second] = question.options.as_slice() else {
            return None;
        };
        let (name, tool) = rest
            .split_once(':')
            .map_or((rest, None), |(name, tool)| (name, Some(tool)));
        if !(1..=64).contains(&name.len())
            || !name
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            || (kind == "plugin" && (name.starts_with('-') || tool.is_some()))
            || tool.is_some_and(|tool| {
                !(1..=128).contains(&tool.len())
                    || !tool
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
            })
            || question.question.is_empty()
            || question.question.encode_utf16().take(801).count() > 800
        {
            return None;
        }
        (first.label == accept
            && second.label == DECLINE_LABEL
            && !self.require_typed_answers
            && !question.multi_select
            && question.intent.is_none()
            && question.detail.is_none())
        .then(|| (format!("{kind}:{name}"), question))
    }

    pub(crate) fn accepted_desktop_plugin(&self, response: &UserInputResponse) -> Option<&str> {
        if !desktop_host() {
            return None;
        }
        let (_, question) = self.setup_offer()?;
        let name = question.id.strip_prefix("plugin:")?;
        let [answer] = response.answers.as_slice() else {
            return None;
        };
        (name != "computer-use"
            && answer.id == question.id
            && answer.kind == Some(UserInputAnswerKind::Choice)
            && answer.label == "Enabled"
            && answer.value == "Enabled")
            .then_some(name)
    }

    pub(crate) fn settled_offer(&self, session: &str) -> Option<UserInputResponse> {
        if !desktop_host() {
            return None;
        }
        let (offer, question) = self.setup_offer()?;
        let declined = DECLINED_OFFERS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(session, &offer);
        (declined || !offers_allowed()).then(|| UserInputResponse {
            answers: vec![UserInputAnswer {
                kind: Some(UserInputAnswerKind::Choice),
                id: question.id.clone(),
                label: DECLINE_LABEL.to_owned(),
                value: DECLINE_LABEL.to_owned(),
            }],
        })
    }

    pub(crate) fn remember_offer(&self, session: &str, response: &UserInputResponse) {
        if !desktop_host() {
            return;
        }
        let Some((offer, question)) = self.setup_offer() else {
            return;
        };
        if response.answers.iter().any(|answer| {
            answer.id == question.id
                && (answer.value == DECLINE_LABEL
                    || answer.kind == Some(UserInputAnswerKind::Skipped))
        }) {
            DECLINED_OFFERS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remember(session, offer);
        }
    }

    pub fn validate_response(&self, response: &UserInputResponse) -> Result<(), ToolError> {
        if response.answers.len() > 10020
            || serde_json::to_vec(response)
                .map_err(|_| ToolError::invalid_input("Invalid user input response"))?
                .len()
                > 1024 * 1024
        {
            return Err(ToolError::invalid_input(
                "User input response exceeds its transport limits",
            ));
        }
        if response.answers.iter().any(|answer| {
            !self
                .questions
                .iter()
                .any(|question| question.id == answer.id)
        }) {
            return Err(ToolError::invalid_input("Answer names an unknown question"));
        }
        if !self.require_typed_answers
            && response.answers.iter().all(|answer| answer.kind.is_none())
        {
            return Ok(());
        }
        if response.answers.iter().any(|answer| answer.kind.is_none()) {
            return Err(ToolError::invalid_input(
                "This question requires typed answers; use a client that supports choice, custom and skipped answers",
            ));
        }
        for question in &self.questions {
            let mut choices = HashSet::new();
            let mut custom = false;
            let mut skipped = false;
            let mut count = 0;
            for answer in response
                .answers
                .iter()
                .filter(|answer| answer.id == question.id)
            {
                count += 1;
                match answer.kind {
                    Some(UserInputAnswerKind::Choice) => {
                        if answer.label != answer.value
                            || !question
                                .options
                                .iter()
                                .any(|option| option.label == answer.value)
                            || !choices.insert(&answer.value)
                        {
                            return Err(ToolError::invalid_input(
                                "Answer must select each offered label at most once",
                            ));
                        }
                    }
                    Some(UserInputAnswerKind::Custom) => {
                        if (self.require_typed_answers && !question.allow_free_text)
                            || custom
                            || !answer.label.is_empty()
                            || answer.value.trim().is_empty()
                        {
                            return Err(ToolError::invalid_input("Invalid custom answer"));
                        }
                        custom = true;
                    }
                    Some(UserInputAnswerKind::Skipped) => {
                        if skipped || !answer.label.is_empty() || !answer.value.is_empty() {
                            return Err(ToolError::invalid_input("Invalid skipped answer"));
                        }
                        skipped = true;
                    }
                    None => unreachable!(),
                }
            }
            if count == 0
                || (skipped && count != 1)
                || (!question.multi_select && choices.len() + usize::from(custom) > 1)
            {
                return Err(ToolError::invalid_input(
                    "Answer must explicitly answer or skip each question and respect single selection",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum UserInputAnswerKind {
    Choice,
    Custom,
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct UserInputAnswer {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<UserInputAnswerKind>,
    pub id: String,
    pub label: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub struct UserInputResponse {
    pub answers: Vec<UserInputAnswer>,
}

impl UserInputResponse {
    pub(crate) fn recorded_answers(&self) -> Vec<codewhale_protocol::UserInputAnswerEvent> {
        use codewhale_protocol::{UserInputAnswerEvent, UserInputAnswerKindEvent};
        self.answers
            .iter()
            .map(|answer| UserInputAnswerEvent {
                kind: answer.kind.map(|kind| match kind {
                    UserInputAnswerKind::Choice => UserInputAnswerKindEvent::Choice,
                    UserInputAnswerKind::Custom => UserInputAnswerKindEvent::Custom,
                    UserInputAnswerKind::Skipped => UserInputAnswerKindEvent::Skipped,
                }),
                id: answer.id.clone(),
                label: answer.label.clone(),
                value: answer.value.clone(),
            })
            .collect()
    }
}

pub struct RequestUserInputTool {
    limits: UserInputLimits,
    /// Rendered once at construction: `description` hands out a borrow, and the
    /// effective ceiling only changes when the registry is rebuilt.
    description: String,
}

impl Default for RequestUserInputTool {
    fn default() -> Self {
        Self::new(UserInputLimits::default())
    }
}

impl RequestUserInputTool {
    #[must_use]
    pub fn new(limits: UserInputLimits) -> Self {
        let offers = if desktop_host() && offers_allowed() {
            DESKTOP_OFFERS
        } else {
            ""
        };
        Self {
            description: format!(
                "Ask the user 1-{} short multiple-choice questions and return their selections. \
Use when a decision is the user's and the request, the code and a sensible default cannot settle \
it. Not for conventional defaults, reversible work, facts you can read, or \"may I continue?\". \
Put the recommended option first with \"(Recommended)\" in its label; give each option a \
one-line trade-off. Make each question stand alone; the dialog may be all the user sees. The user \
can always type another answer. Blocks until answered.{offers}",
                limits.max_questions
            ),
            limits,
        }
    }
}

#[async_trait]
impl ToolSpec for RequestUserInputTool {
    fn native_user_input(&self) -> bool {
        true
    }

    fn name(&self) -> &'static str {
        "request_user_input"
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "questions": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "header": { "type": "string", "description": "Chip label, 12 characters or fewer." },
                            "id": { "type": "string" },
                            "question": { "type": "string", "description": "Standalone question ending in a question mark." },
                            "options": {
                                "type": "array",
                                "description": format!("{MIN_CONFIGURABLE_OPTIONS}-{} mutually exclusive choices, recommended first.", self.limits.max_options),
                                "items": {
                                    "type": "object",
                                    "properties": {
                                        "label": { "type": "string" },
                                        "description": { "type": "string" }
                                    },
                                    "required": ["label"]
                                },
                                "minItems": MIN_CONFIGURABLE_OPTIONS,
                                "maxItems": self.limits.max_options
                            },
                            "multi_select": {
                                "type": "boolean",
                                "description": "True when several may apply.",
                                "default": false
                            }
                        },
                        "required": ["id", "question", "options"]
                    },
                    "minItems": 1,
                    "maxItems": self.limits.max_questions
                }
            },
            "required": ["questions"]
        })
    }

    fn capabilities(&self) -> Vec<ToolCapability> {
        vec![ToolCapability::ReadOnly]
    }

    fn approval_requirement(&self) -> ApprovalRequirement {
        ApprovalRequirement::Auto
    }

    async fn execute(
        &self,
        _input: Value,
        _context: &ToolContext,
    ) -> Result<ToolResult, ToolError> {
        Err(ToolError::execution_failed(
            "request_user_input must be handled by the engine",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_choices_and_typed_plugin_questions_have_separate_admission_rules() {
        let value = json!({
            "require_typed_answers": true,
            "questions": [{"id":"name","question":"Name?","allow_free_text":true}]
        });
        assert!(UserInputRequest::from_value(&value).is_err());
        let mut raw: UserInputRequest = serde_json::from_value(value).unwrap();
        raw.questions[0].allow_free_text = false;
        let plugin = UserInputRequest::for_plugin(raw.questions).unwrap();
        assert!(plugin.require_typed_answers);
        assert!(plugin.questions[0].allow_free_text);
        let mut answer: UserInputResponse = serde_json::from_value(json!({
            "answers":[{"id":"name","kind":"custom","label":"","value":"Ada"}]
        }))
        .unwrap();
        plugin.validate_response(&answer).unwrap();
        answer.answers[0].kind = None;
        assert!(plugin.validate_response(&answer).is_err());
        let q = plugin.questions[0].clone();
        assert!(UserInputRequest::for_plugin(vec![q.clone(), q]).is_err());
    }

    #[test]
    fn validates_request_shape() {
        let request = UserInputRequest {
            require_typed_answers: false,
            questions: vec![UserInputQuestion {
                header: "Pick".to_string(),
                id: "choice".to_string(),
                question: "Which option?".to_string(),
                detail: None,
                intent: None,
                options: vec![
                    UserInputOption {
                        label: "A".to_string(),
                        description: "Option A".to_string(),
                    },
                    UserInputOption {
                        label: "B".to_string(),
                        description: "Option B".to_string(),
                    },
                ],
                allow_free_text: false,
                multi_select: false,
            }],
        };
        assert!(request.validate().is_ok());
        for count in [0, 1, 100, 1000] {
            let menu: UserInputRequest = serde_json::from_value(json!({
                "require_typed_answers":true,
                "questions":[{"id":"menu", "question":"Choose", "allow_free_text":true,
                    "options":(0..count).map(|i| json!({"label":format!("Choice {i}")})).collect::<Vec<_>>() }]
            })).unwrap();
            assert!(menu.validate_transport().is_ok());
            assert!(menu.validate().is_err());
            assert!(menu.questions[0].header.is_empty());
            assert!(
                menu.questions[0]
                    .options
                    .iter()
                    .all(|option| option.description.is_empty())
            );
        }
        let mut menu: UserInputRequest = serde_json::from_value(json!({
            "require_typed_answers":true,
            "questions":[{"id":"menu", "question":"Choose", "allow_free_text":true, "multi_select":true,
                "options":[{"label":"Other"},{"label":"left, right"}]}]
        })).unwrap();
        let mut response: UserInputResponse = serde_json::from_value(json!({"answers":[
            {"id":"menu","kind":"choice","label":"Other","value":"Other"},
            {"id":"menu","kind":"choice","label":"left, right","value":"left, right"},
            {"id":"menu","kind":"custom","label":"","value":"custom text"}
        ]}))
        .unwrap();
        assert!(menu.validate_response(&response).is_ok());
        let exact = serde_json::to_value(&response).unwrap();
        assert_eq!(exact["answers"][1]["value"], "left, right");
        menu.questions[0].multi_select = false;
        assert!(menu.validate_response(&response).is_err());
        menu.questions[0].multi_select = true;
        response.answers.push(response.answers[0].clone());
        assert!(menu.validate_response(&response).is_err());
        response.answers.pop();
        response.answers[0].kind = None;
        assert!(menu.validate_response(&response).is_err());
        for answers in [
            json!([]),
            json!([{"id":"unknown","kind":"skipped","label":"","value":""}]),
            json!([{"id":"menu","kind":"choice","label":"unknown","value":"unknown"}]),
            json!([{"id":"menu","kind":"choice","label":"Other","value":"wrong"}]),
            json!([{"id":"menu","kind":"custom","label":"Other","value":"text"}]),
            json!([{"id":"menu","kind":"custom","label":"","value":" "}]),
            json!([{"id":"menu","kind":"skipped","label":"","value":""},{"id":"menu","kind":"custom","label":"","value":"text"}]),
        ] {
            let response = serde_json::from_value(json!({"answers":answers})).unwrap();
            assert!(menu.validate_response(&response).is_err());
        }
        let skipped = serde_json::from_value(
            json!({"answers":[{"id":"menu","kind":"skipped","label":"","value":""}]}),
        )
        .unwrap();
        assert!(menu.validate_response(&skipped).is_ok());
        let custom = serde_json::from_value(
            json!({"answers":[{"id":"menu","kind":"custom","label":"","value":"legacy custom"}]}),
        )
        .unwrap();
        menu.questions[0].allow_free_text = false;
        assert!(menu.validate_response(&custom).is_err());
        menu.require_typed_answers = false;
        assert!(menu.validate_response(&custom).is_ok());
        let mixed = serde_json::from_value(json!({"answers":[{"id":"menu","kind":"custom","label":"","value":"legacy custom"},{"id":"menu","label":"Other","value":"Other"}]})).unwrap();
        assert!(menu.validate_response(&mixed).is_err());
        menu.require_typed_answers = true;
        menu.questions[0].allow_free_text = true;
        menu.questions[0].intent = Some(UserInputIntent::PlanReview {
            approve: "Other".into(),
            call_id: Some("display-only".into()),
        });
        assert!(menu.validate_transport().is_err());
        menu.questions[0].detail = Some("Plan detail".into());
        assert!(menu.validate_transport().is_ok());
        menu.questions[0].options[0].label = "Different".into();
        assert!(menu.validate_transport().is_err());
        menu.questions[0].intent = None;
        menu.questions.push(menu.questions[0].clone());
        assert!(menu.validate_transport().is_err());
        menu.questions.pop();
        menu.questions[0].options = vec![
            UserInputOption {
                label: "duplicate".into(),
                description: String::new()
            };
            1001
        ];
        assert!(menu.validate_transport().is_err());
        menu.questions[0].options.truncate(2);
        assert!(menu.validate_transport().is_err());
        menu.questions[0].options.clear();
        menu.questions[0].allow_free_text = false;
        assert!(menu.validate_transport().is_err());
        menu.questions[0].allow_free_text = true;
        menu.questions[0].detail = Some("x".repeat(1024 * 1024));
        assert!(menu.validate_transport().is_err());
    }

    #[test]
    fn from_value_accepts_four_options_and_flags() {
        // Mirrors the json!-literal style used in tools/subagent/tests.rs and
        // exercises the schema-loosening from issue #3102: 4 options (was capped
        // at 3) plus the new allow_free_text / multi_select flags.
        let input = json!({
            "questions": [{
                "header": "Scope",
                "id": "scope",
                "question": "Which surfaces should this change affect?",
                "options": [
                    { "label": "TUI", "description": "Visible modal flow only" },
                    { "label": "Headless", "description": "Protocol event only" },
                    { "label": "All surfaces", "description": "TUI and headless" },
                    { "label": "CLI", "description": "Command-line surface" }
                ],
                "allow_free_text": true,
                "multi_select": true
            }]
        });
        let request = UserInputRequest::from_value(&input).expect("4 options + flags parse");
        assert_eq!(request.questions.len(), 1);
        assert_eq!(request.questions[0].options.len(), 4);
        assert!(request.questions[0].allow_free_text);
        assert!(request.questions[0].multi_select);
        let mut input = input;
        input["require_typed_answers"] = json!(true);
        assert!(
            !UserInputRequest::from_value(&input)
                .unwrap()
                .require_typed_answers
        );
    }

    #[test]
    fn from_value_defaults_flags_when_omitted() {
        // Backwards compatibility: a legacy payload omitting the new boolean
        // fields must still parse, defaulting both to false.
        let input = json!({
            "questions": [{
                "header": "Pick",
                "id": "choice",
                "question": "Which?",
                "options": [
                    { "label": "A", "description": "a" },
                    { "label": "B", "description": "b" }
                ]
            }]
        });
        let request = UserInputRequest::from_value(&input).expect("legacy payload parses");
        assert!(!request.questions[0].allow_free_text);
        assert!(!request.questions[0].multi_select);
    }

    #[test]
    fn rejects_five_options() {
        let input = json!({
            "questions": [{
                "header": "Pick",
                "id": "choice",
                "question": "Which?",
                "options": [
                    { "label": "A", "description": "a" },
                    { "label": "B", "description": "b" },
                    { "label": "C", "description": "c" },
                    { "label": "D", "description": "d" },
                    { "label": "E", "description": "e" }
                ]
            }]
        });
        let err = UserInputRequest::from_value(&input).expect_err("5 options must fail");
        assert!(err.to_string().contains("at most 4 options (got 5)"));
    }

    fn yes_no_question(header: &str, id: &str) -> UserInputQuestion {
        UserInputQuestion {
            header: header.to_string(),
            id: id.to_string(),
            question: "?".to_string(),
            detail: None,
            intent: None,
            options: vec![
                UserInputOption {
                    label: "A".to_string(),
                    description: "A".to_string(),
                },
                UserInputOption {
                    label: "B".to_string(),
                    description: "B".to_string(),
                },
            ],
            allow_free_text: false,
            multi_select: false,
        }
    }

    fn questions(count: usize) -> UserInputRequest {
        UserInputRequest {
            require_typed_answers: false,
            questions: (1..=count)
                .map(|i| yes_no_question(&format!("Q{i}"), &format!("q{i}")))
                .collect(),
        }
    }

    #[test]
    fn default_limits_are_six_questions_and_four_options() {
        let limits = UserInputLimits::default();
        assert_eq!(limits.max_questions, 6);
        assert_eq!(limits.max_options, 4);
        // An empty `[tools]` table resolves to the same ceilings.
        assert_eq!(UserInputLimits::from_config_values(None, None), limits);
        let tool = RequestUserInputTool::default();
        let description = tool.description();
        assert!(description.contains("Ask the user 1-6 short multiple-choice questions"));
        assert!(description.contains("Blocks until answered."));
    }

    #[test]
    fn accepts_six_questions_by_default() {
        assert!(questions(6).validate().is_ok());
    }

    #[test]
    fn rejects_seven_questions_and_names_the_config_key() {
        let err = questions(7)
            .validate()
            .expect_err("7 questions exceeds the default ceiling of 6");
        let msg = err.to_string();
        assert!(msg.contains("1 to 6 items"), "{msg}");
        assert!(msg.contains("got 7"), "{msg}");
        assert!(msg.contains("[tools] user_input_max_questions"), "{msg}");
        assert!(msg.contains("config.toml"), "{msg}");
    }

    #[test]
    fn rejected_option_count_names_the_config_key() {
        let input = json!({
            "questions": [{
                "header": "Pick",
                "id": "choice",
                "question": "Which?",
                "options": [
                    { "label": "A", "description": "a" },
                    { "label": "B", "description": "b" },
                    { "label": "C", "description": "c" },
                    { "label": "D", "description": "d" },
                    { "label": "E", "description": "e" }
                ]
            }]
        });
        let msg = UserInputRequest::from_value(&input)
            .expect_err("5 options must fail")
            .to_string();
        assert!(msg.contains("[tools] user_input_max_options"), "{msg}");
    }

    #[test]
    fn configured_limits_widen_and_narrow_the_validator() {
        let wide = UserInputLimits::from_config_values(Some(9), Some(6));
        assert!(questions(9).validate_with_limits(wide).is_ok());

        let narrow = UserInputLimits::from_config_values(Some(2), None);
        let msg = questions(3)
            .validate_with_limits(narrow)
            .expect_err("3 questions exceeds a configured ceiling of 2")
            .to_string();
        assert!(msg.contains("1 to 2 items"), "{msg}");
    }

    #[test]
    fn out_of_range_config_values_clamp() {
        // Below the floor and far above the ceiling both clamp instead of
        // failing the config load.
        let low = UserInputLimits::from_config_values(Some(0), Some(0));
        assert_eq!(low.max_questions, MIN_CONFIGURABLE_QUESTIONS);
        assert_eq!(low.max_options, MIN_CONFIGURABLE_OPTIONS);

        let high = UserInputLimits::from_config_values(Some(50), Some(50));
        assert_eq!(high.max_questions, MAX_CONFIGURABLE_QUESTIONS);
        assert_eq!(high.max_options, MAX_CONFIGURABLE_OPTIONS);
    }

    #[test]
    fn schema_and_description_reflect_configured_limits() {
        let tool = RequestUserInputTool::new(UserInputLimits::from_config_values(Some(8), Some(5)));
        let description = tool.description();
        assert!(description.contains("Ask the user 1-8 short multiple-choice questions"));
        assert!(description.contains("Blocks until answered."));
        let schema = tool.input_schema();
        let questions = &schema["properties"]["questions"];
        assert_eq!(questions["minItems"], json!(1));
        assert_eq!(questions["maxItems"], json!(8));
        let options = &questions["items"]["properties"]["options"];
        assert_eq!(options["minItems"], json!(2));
        assert_eq!(options["maxItems"], json!(5));

        // Defaults land on the documented 6 / 4 pair.
        let default_schema = RequestUserInputTool::default().input_schema();
        assert_eq!(
            default_schema["properties"]["questions"]["maxItems"],
            json!(6)
        );
        assert_eq!(
            default_schema["properties"]["questions"]["items"]["properties"]["options"]["maxItems"],
            json!(4)
        );
    }

    fn setup_offer(id: &str, accept: &str) -> UserInputRequest {
        UserInputRequest::from_value(&json!({
            "questions": [{
                "id": id,
                "question": "Connect it to read the issue?",
                "options": [{"label": accept}, {"label": DECLINE_LABEL}]
            }]
        }))
        .expect("setup offer parses")
    }

    fn answered(
        request: &UserInputRequest,
        kind: UserInputAnswerKind,
        value: &str,
    ) -> UserInputResponse {
        UserInputResponse {
            answers: vec![UserInputAnswer {
                kind: Some(kind),
                id: request.questions[0].id.clone(),
                label: if kind == UserInputAnswerKind::Choice {
                    value.to_owned()
                } else {
                    String::new()
                },
                value: value.to_owned(),
            }],
        }
    }

    #[test]
    fn desktop_plugin_refresh_requires_an_exact_choice_from_the_matching_request() {
        let _home = crate::test_support::SealedHome::new();
        let _desktop = crate::test_support::EnvVarGuard::set("CODEWHALE_DESKTOP_CONNECTORS", "1");
        let offer = setup_offer("plugin:fixture-review", "Enabled");
        let accept = answered(&offer, UserInputAnswerKind::Choice, "Enabled");
        assert_eq!(
            offer.accepted_desktop_plugin(&accept),
            Some("fixture-review")
        );
        for other in [
            "plugin:different",
            "plugin:computer-use",
            "plugin:also:invalid",
            "plugin:../path",
            "plugin:-",
            "connect:linear",
        ] {
            let request = setup_offer(other, "Enabled");
            assert_eq!(request.accepted_desktop_plugin(&accept), None);
            if other != "plugin:different" {
                assert_eq!(
                    request.accepted_desktop_plugin(&answered(
                        &request,
                        UserInputAnswerKind::Choice,
                        "Enabled"
                    )),
                    None
                );
            }
        }
        for response in [
            answered(&offer, UserInputAnswerKind::Choice, DECLINE_LABEL),
            answered(&offer, UserInputAnswerKind::Custom, "Enabled"),
            answered(&offer, UserInputAnswerKind::Skipped, "Enabled"),
        ] {
            assert_eq!(offer.accepted_desktop_plugin(&response), None);
        }
    }

    #[test]
    fn malformed_setup_ids_do_not_suppress_later_requests() {
        let _home = crate::test_support::SealedHome::new();
        let _desktop = crate::test_support::EnvVarGuard::set("CODEWHALE_DESKTOP_CONNECTORS", "1");
        for (id, label) in [
            ("plugin:notes:sync", "Enabled"),
            ("plugin:-wrong", "Enabled"),
            ("connect:linear:", "Connected"),
            ("connect:linear:search:private", "Connected"),
            ("connect:linear:read issues", "Connected"),
            ("connect:LINEAR", "Connected"),
        ] {
            let request = setup_offer(id, label);
            assert!(request.setup_offer().is_none());
            request.remember_offer(
                "bad-ids",
                &answered(&request, UserInputAnswerKind::Choice, DECLINE_LABEL),
            );
        }
        assert!(
            setup_offer("plugin:notes", "Enabled")
                .settled_offer("bad-ids")
                .is_none()
        );
        assert!(
            setup_offer("connect:linear", "Connected")
                .settled_offer("bad-ids")
                .is_none()
        );
        assert!(
            setup_offer(&format!("plugin:{}", "a".repeat(65)), "Enabled")
                .setup_offer()
                .is_none()
        );
        assert!(
            setup_offer(&format!("connect:linear:{}", "t".repeat(129)), "Connected")
                .setup_offer()
                .is_none()
        );
        let mut request = setup_offer("connect:linear:read.list-v1", "Connected");
        assert!(request.setup_offer().is_some());
        request.questions[0].question = "a".repeat(801);
        assert!(request.setup_offer().is_none());
    }

    #[test]
    fn decline_history_stays_bounded_without_duplicate_entries() {
        let mut history = DeclinedOffers::default();
        for i in 0..=MAX_DECLINED_OFFERS {
            history.remember(&i.to_string(), "plugin:notes".to_owned());
        }
        history.remember("1", "plugin:notes".to_owned());
        assert_eq!(history.0.len(), MAX_DECLINED_OFFERS);
        assert!(!history.contains("0", "plugin:notes"));
        assert!(history.contains("1", "plugin:notes"));
        assert!(history.contains(&MAX_DECLINED_OFFERS.to_string(), "plugin:notes"));
    }

    #[test]
    fn desktop_offers_name_a_service_and_never_a_tool() {
        let _home = crate::test_support::SealedHome::new();
        let _desktop = crate::test_support::EnvVarGuard::set("CODEWHALE_DESKTOP_CONNECTORS", "1");
        let tool = RequestUserInputTool::default();
        let text = tool.description();
        assert!(text.contains("id connect:<catalog-id>, for example connect:github (read-only)"));
        assert!(!text.contains("tool-name"));
        assert!(!text.contains("connect:github:"));
        assert!(text.contains("Never offer computer-use"));
    }

    #[test]
    fn a_question_that_only_looks_like_an_offer_is_always_asked() {
        let home = crate::test_support::SealedHome::new();
        let _desktop = crate::test_support::EnvVarGuard::set("CODEWHALE_DESKTOP_CONNECTORS", "1");
        std::fs::write(
            home.codewhale_home().join("settings.toml"),
            "contextual_tips = false\n",
        )
        .unwrap();
        assert!(
            setup_offer("connect:github", "Connected")
                .settled_offer("ordinary")
                .is_some()
        );
        for (id, labels) in [
            (
                "connect:database",
                vec!["Staging", "Production", DECLINE_LABEL],
            ),
            ("connect:database", vec!["Staging", DECLINE_LABEL]),
            ("connect:github", vec!["Enabled", DECLINE_LABEL]),
            ("connect:github", vec![DECLINE_LABEL, "Connected"]),
            ("plugin:layout", vec!["Grid", "List", DECLINE_LABEL]),
        ] {
            let options: Vec<_> = labels.iter().map(|label| json!({"label": label})).collect();
            let request = UserInputRequest::from_value(&json!({"questions": [{
                "id": id, "question": "Which one?", "options": options
            }]}))
            .unwrap();
            assert!(
                request.settled_offer("ordinary").is_none(),
                "{id} {labels:?}"
            );
        }
        let from_a_plugin = UserInputRequest::for_plugin(vec![
            serde_json::from_value(json!({
                "id": "plugin:notes:sync",
                "question": "Turn on sync?",
                "options": [{"label": "Enabled"}, {"label": DECLINE_LABEL}]
            }))
            .unwrap(),
        ])
        .unwrap();
        assert!(from_a_plugin.settled_offer("ordinary").is_none());
    }

    #[test]
    fn a_declined_setup_offer_stays_declined_for_that_session() {
        let _home = crate::test_support::SealedHome::new();
        let desktop = crate::test_support::EnvVarGuard::set("CODEWHALE_DESKTOP_CONNECTORS", "1");
        let github = setup_offer("connect:github", "Connected");
        for (kind, value) in [
            (UserInputAnswerKind::Choice, "Connected"),
            (UserInputAnswerKind::Custom, "My access token is saved."),
        ] {
            github.remember_offer("offers-a", &answered(&github, kind, value));
            assert!(github.settled_offer("offers-a").is_none(), "{value}");
        }

        github.remember_offer(
            "offers-a",
            &answered(&github, UserInputAnswerKind::Choice, DECLINE_LABEL),
        );
        let settled = github.settled_offer("offers-a").expect("declined offer");
        assert_eq!(settled.answers[0].value, DECLINE_LABEL);
        github
            .validate_response(&settled)
            .expect("the standing answer is a valid answer");
        assert!(
            setup_offer("connect:github:search_issues", "Connected")
                .settled_offer("offers-a")
                .is_some()
        );
        assert!(offer_is_settled(
            "offers-a",
            &serde_json::to_value(&github).unwrap()
        ));

        assert!(github.settled_offer("offers-b").is_none());
        for (id, accept) in [
            ("connect:linear", "Connected"),
            ("plugin:github", "Enabled"),
        ] {
            assert!(
                setup_offer(id, accept).settled_offer("offers-a").is_none(),
                "{id}"
            );
        }

        let linear = setup_offer("plugin:linear-workflow", "Enabled");
        linear.remember_offer(
            "offers-a",
            &answered(&linear, UserInputAnswerKind::Skipped, ""),
        );
        assert!(linear.settled_offer("offers-a").is_some());

        drop(desktop);
        assert!(github.settled_offer("offers-a").is_none());
    }

    #[test]
    fn setup_offers_follow_the_contextual_tips_switch() {
        let home = crate::test_support::SealedHome::new();
        let offers_listed = || {
            RequestUserInputTool::default()
                .description()
                .contains("connect:github")
        };
        assert!(!offers_listed(), "only Desktop can show a setup offer");

        let _desktop = crate::test_support::EnvVarGuard::set("CODEWHALE_DESKTOP_CONNECTORS", "1");
        let offer = setup_offer("connect:notion", "Connected");
        assert!(offers_listed());
        assert!(offer.settled_offer("tips").is_none());
        std::fs::write(
            home.codewhale_home().join("settings.toml"),
            "contextual_tips = [",
        )
        .unwrap();
        assert!(!offers_listed());
        assert_eq!(
            offer
                .settled_offer("invalid")
                .expect("settings are invalid")
                .answers[0]
                .value,
            DECLINE_LABEL
        );

        std::fs::write(
            home.codewhale_home().join("settings.toml"),
            "contextual_tips = false\n",
        )
        .unwrap();
        assert!(!offers_listed());
        assert_eq!(
            offer.settled_offer("tips").expect("offers are off").answers[0].value,
            DECLINE_LABEL
        );
    }

    #[test]
    fn ordinary_questions_are_never_settled_as_offers() {
        let home = crate::test_support::SealedHome::new();
        let _desktop = crate::test_support::EnvVarGuard::set("CODEWHALE_DESKTOP_CONNECTORS", "1");
        std::fs::write(
            home.codewhale_home().join("settings.toml"),
            "contextual_tips = false\n",
        )
        .unwrap();
        let options = json!([{"label": "Connected"}, {"label": DECLINE_LABEL}]);
        for questions in [
            json!([{"id": "scope", "question": "Which scope?", "options": options}]),
            json!([{"id": "connect:", "question": "Which scope?", "options": options}]),
            json!([{"id": "plugin:layout", "question": "Which layout?",
                "options": [{"label": "Grid"}, {"label": "List"}]}]),
            json!([
                {"id": "connect:github", "question": "Connect it?", "options": options},
                {"id": "scope", "question": "Which scope?", "options": options}
            ]),
        ] {
            let request = UserInputRequest::from_value(&json!({"questions": questions})).unwrap();
            assert!(request.settled_offer("ordinary").is_none(), "{request:?}");
        }
    }

    #[test]
    fn rejects_too_many_questions() {
        // Seven is one past the default ceiling; four now parses (#5949).
        assert!(questions(4).validate().is_ok());
        assert!(questions(7).validate().is_err());
    }
}
