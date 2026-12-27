use anyhow::Result;
use serde::Deserialize;

/// Opt-in decision-model guardian route for Auto-Review. Absent leaves the
/// text reviewer as the default.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct AutoReviewDecisionConfig {
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default, alias = "baseUrl")]
    pub base_url: Option<String>,
    #[serde(default, alias = "apiKeyEnv")]
    pub api_key_env: Option<String>,
    #[serde(default, alias = "minConfidence")]
    pub min_confidence: Option<f64>,
    #[serde(default, alias = "timeoutSecs")]
    pub timeout_secs: Option<u64>,
}

pub const DEFAULT_AUTO_REVIEW_DECISION_MIN_CONFIDENCE: f64 = 0.75;
pub const DEFAULT_AUTO_REVIEW_DECISION_TIMEOUT_SECS: u64 = 90;
pub const MAX_AUTO_REVIEW_DECISION_TIMEOUT_SECS: u64 = 300;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AutoReviewRuleConfig {
    pub id: Option<String>,
    #[serde(default, alias = "toolName", alias = "tool_name")]
    pub tool: Option<String>,
    #[serde(default, alias = "actionKind", alias = "action_kind")]
    pub action_kind: Option<String>,
    #[serde(default, alias = "textContains")]
    pub(crate) text_contains: Option<String>,
    pub reason: Option<String>,
}

impl AutoReviewConfig {
    pub(super) fn validate(&self) -> Result<()> {
        if let Some(reviewer_model) = self.reviewer_model.as_deref() {
            validate_auto_review_reviewer_model(reviewer_model)?;
        }
        if let Some(decision) = &self.decision {
            decision.validate()?;
        }
        validate_auto_review_rules("allow", &self.allow)?;
        validate_auto_review_rules("block", &self.block)?;
        validate_auto_review_environment(&self.environment)?;
        Ok(())
    }
}

impl AutoReviewDecisionConfig {
    fn validate(&self) -> Result<()> {
        let provider = self.provider.as_deref().map(str::trim).unwrap_or("");
        if !matches!(
            provider.to_ascii_lowercase().as_str(),
            "openrouter" | "typesafe" | "typesafe-ai"
        ) {
            anyhow::bail!(
                "Invalid auto_review.decision.provider: expected \"openrouter\" or \"typesafe\"."
            );
        }
        let model = self.model.as_deref().map(str::trim).unwrap_or("");
        if model.is_empty()
            || model
                .chars()
                .any(|ch| ch.is_whitespace() || ch.is_control())
            || model.len() > 256
        {
            anyhow::bail!(
                "Invalid auto_review.decision.model: expected a non-empty model identifier of at most 256 characters without whitespace or control characters."
            );
        }
        if let Some(base_url) = &self.base_url {
            let trimmed = base_url.trim();
            if trimmed.is_empty()
                || base_url != trimmed
                || trimmed
                    .chars()
                    .any(|ch| ch.is_whitespace() || ch.is_control())
            {
                anyhow::bail!(
                    "Invalid auto_review.decision.base_url: expected a non-empty URL without whitespace or control characters."
                );
            }
        }
        if let Some(api_key_env) = &self.api_key_env {
            let trimmed = api_key_env.trim();
            if trimmed.is_empty()
                || api_key_env != trimmed
                || trimmed
                    .chars()
                    .any(|ch| ch.is_whitespace() || ch.is_control())
            {
                anyhow::bail!(
                    "Invalid auto_review.decision.api_key_env: expected an environment variable name without whitespace or control characters."
                );
            }
        }
        if let Some(min_confidence) = self.min_confidence
            && (!min_confidence.is_finite() || !(0.0..=1.0).contains(&min_confidence))
        {
            anyhow::bail!(
                "Invalid auto_review.decision.min_confidence: expected a number between 0 and 1."
            );
        }
        Ok(())
    }

    #[must_use]
    pub fn provider(&self) -> Option<&str> {
        self.provider
            .as_deref()
            .map(str::trim)
            .filter(|provider| !provider.is_empty())
    }

    #[must_use]
    pub fn model(&self) -> Option<&str> {
        self.model
            .as_deref()
            .map(str::trim)
            .filter(|model| !model.is_empty())
    }

    #[must_use]
    pub fn min_confidence(&self) -> f64 {
        self.min_confidence
            .filter(|value| value.is_finite())
            .unwrap_or(DEFAULT_AUTO_REVIEW_DECISION_MIN_CONFIDENCE)
            .clamp(0.0, 1.0)
    }

    #[must_use]
    pub fn timeout_secs(&self) -> u64 {
        self.timeout_secs
            .filter(|secs| *secs > 0)
            .unwrap_or(DEFAULT_AUTO_REVIEW_DECISION_TIMEOUT_SECS)
            .min(MAX_AUTO_REVIEW_DECISION_TIMEOUT_SECS)
    }
}
