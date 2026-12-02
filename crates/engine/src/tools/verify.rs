//! Adversarial critic used by `GoalGate` (`goal.rs`).

use serde::{Deserialize, Serialize};

use crate::client::CodewhaleClient;
use crate::llm_client::LlmClient;
use crate::reasoning_preference::ReasoningEffort;
use codewhale_models::{ContentBlock, Message, MessageRequest, Role, SystemPrompt};
use codewhale_util::utils::truncate_with_ellipsis;

use super::spec::ToolError;

/// Total evidence budget handed to the critic. Kept well under a turn so the
/// critic has room to reason. Large diffs/files are truncated with a marker.
const DEFAULT_MAX_EVIDENCE_CHARS: usize = 120_000;
/// Cap on the raw-text fallback summary when the critic returns non-JSON.
const FALLBACK_SUMMARY_MAX_CHARS: usize = 4_000;

tokio::task_local! {
    static VERIFY_ACTIVE: ();
}

const CRITIC_SYSTEM_PROMPT: &str = "You are an adversarial critic performing a rigorous \
self-review of a code change on behalf of the engineer who wrote it. Your job is to REFUTE the \
claim, not to praise it. Assume the change is WRONG or INCOMPLETE until the evidence proves \
otherwise.\n\
\n\
Hunt specifically for: correctness bugs; requirements that are only partially met or silently \
dropped; unhandled edge cases (empty / huge / malformed input, concurrency and re-entrancy, \
error and failure paths, off-by-one, integer overflow, null/None); regressions in existing \
behaviour; and tests that pass but assert the wrong thing (green-CI-but-wrong). Prefer a small \
number of concrete, evidence-backed findings over vague concerns. Cite `path:line` from the \
evidence whenever you can. If, after a genuine effort to break it, you cannot refute the claim, \
say so honestly rather than inventing problems.\n\
\n\
Return ONLY valid JSON (no prose, no markdown fences) matching this schema:\n\
{\n\
  \"verdict\": \"refuted\" | \"upheld\" | \"uncertain\",\n\
  \"summary\": \"<= 3 sentence adversarial assessment\",\n\
  \"findings\": [\n\
    {\n\
      \"severity\": \"critical\" | \"high\" | \"medium\" | \"low\",\n\
      \"issue\": \"what is wrong or unproven\",\n\
      \"evidence\": \"where/why, path:line when possible\",\n\
      \"suggested_fix\": \"concrete, actionable fix\"\n\
    }\n\
  ],\n\
  \"unresolved_risk\": true | false\n\
}\n\
Set verdict=refuted if you found at least one critical or high finding; upheld only if you \
genuinely could not refute the claim; uncertain if the evidence was insufficient to decide. Set \
unresolved_risk=true whenever any unaddressed correctness risk remains.";

/// A single adversarial finding the agent should address.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CritiqueFinding {
    /// Normalized to one of `critical` / `high` / `medium` / `low`.
    #[serde(default)]
    pub severity: String,
    /// What is wrong or unproven.
    #[serde(default)]
    pub issue: String,
    /// Where/why, ideally `path:line`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<String>,
    /// Concrete, actionable fix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_fix: Option<String>,
}

/// Structured result of a critique pass.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CritiqueReport {
    /// `refuted` (found a real problem), `upheld` (could not refute), or
    /// `uncertain` (insufficient evidence / unstructured critic output).
    #[serde(default)]
    pub verdict: String,
    /// Short adversarial assessment.
    #[serde(default)]
    pub summary: String,
    /// Concrete findings the agent must address before claiming done.
    #[serde(default)]
    pub findings: Vec<CritiqueFinding>,
    /// True whenever an unaddressed correctness risk remains. Forced `true` by
    /// any finding at `medium` severity or above (only `low` nits are exempt),
    /// regardless of what the critic self-reported, so "green-but-wrong"
    /// changes are not waved through.
    #[serde(default)]
    pub unresolved_risk: bool,
}

impl CritiqueReport {
    /// Parse the critic's raw response text into a structured report, tolerating
    /// bare JSON, a fenced ```json block, or free-form prose (fallback).
    #[must_use]
    pub fn from_model_text(raw: &str) -> Self {
        if let Some(parsed) = parse_report_json(raw) {
            return parsed.normalize();
        }
        if let Some(block) = extract_json_block(raw)
            && let Some(parsed) = parse_report_json(block)
        {
            return parsed.normalize();
        }
        Self::fallback(raw).normalize()
    }

    /// The critic returned something we could not parse as JSON. Fail safe:
    /// treat it as unresolved risk rather than a clean bill of health.
    fn fallback(raw: &str) -> Self {
        let trimmed = raw.trim();
        let summary = if trimmed.is_empty() {
            "Critic returned no output; treat the change as unverified.".to_string()
        } else {
            format!(
                "Critic returned unstructured output (treated as unresolved risk):\n{}",
                truncate_with_ellipsis(trimmed, FALLBACK_SUMMARY_MAX_CHARS, "\n...[truncated]\n")
            )
        };
        Self {
            verdict: "uncertain".to_string(),
            summary,
            findings: Vec::new(),
            unresolved_risk: true,
        }
    }

    /// Canonicalize severities/verdict and derive a fail-safe `unresolved_risk`.
    fn normalize(mut self) -> Self {
        self.summary = self.summary.trim().to_string();
        for finding in &mut self.findings {
            finding.severity = normalize_severity(&finding.severity);
            finding.issue = finding.issue.trim().to_string();
            finding.evidence = normalize_optional(finding.evidence.take());
            finding.suggested_fix = normalize_optional(finding.suggested_fix.take());
        }

        // `has_serious` (critical/high) refutes the claim outright.
        let has_serious = self
            .findings
            .iter()
            .any(|f| matches!(f.severity.as_str(), "critical" | "high"));
        // `has_blocking` (medium-or-above, i.e. anything that is not a `low`
        // nit) is a real unresolved correctness concern: it must force
        // `unresolved_risk` and forbid an `upheld` verdict, even if the critic
        // self-reported `unresolved_risk = false`. This closes the green-but-
        // wrong gap where verdict=upheld + a MEDIUM finding + critic-set
        // `unresolved_risk=false` reported "no unresolved risk". `low`-only
        // findings are intentionally exempt so nits don't block a claim.
        let has_blocking = self
            .findings
            .iter()
            .any(|f| matches!(f.severity.as_str(), "critical" | "high" | "medium"));

        // Verdict: honour an explicit, recognized value; otherwise infer.
        // Precedence: any serious finding => refuted; else any blocking
        // (medium) finding => uncertain (never upheld); else honour the critic.
        self.verdict = match self.verdict.trim().to_ascii_lowercase().as_str() {
            "refuted" | "rejected" | "fail" | "failed" => "refuted".to_string(),
            "upheld" | "confirmed" | "pass" | "passed" | "ok" => {
                if has_serious {
                    "refuted".to_string()
                } else if has_blocking {
                    // A medium finding is a genuine open concern — the claim
                    // cannot be "upheld" while it stands.
                    "uncertain".to_string()
                } else {
                    "upheld".to_string()
                }
            }
            "" => {
                if has_serious {
                    "refuted".to_string()
                } else {
                    "uncertain".to_string()
                }
            }
            _ => "uncertain".to_string(),
        };

        // Fail safe: any medium-or-above finding => unresolved risk, regardless
        // of what the model set.
        self.unresolved_risk = self.unresolved_risk || has_blocking;
        self
    }

    #[cfg(test)]
    #[must_use]
    fn highest_severity(&self) -> &'static str {
        for level in ["critical", "high", "medium", "low"] {
            if self.findings.iter().any(|f| f.severity == level) {
                return level;
            }
        }
        "none"
    }
}

struct CritiqueInput {
    claim: String,
    requirement: Option<String>,
    focus: Option<String>,
    evidence: Vec<EvidenceBlock>,
    no_code_evidence: bool,
}

struct EvidenceBlock {
    label: String,
    body: String,
}

struct CritiqueRun {
    report: CritiqueReport,
    incomplete_stop_reason: Option<String>,
}

pub(crate) async fn judge_claim(
    client: &CodewhaleClient,
    model: &str,
    claim: String,
    requirement: String,
    origin: Option<crate::cost_status::NativeUsageOrigin>,
) -> Result<CritiqueReport, ToolError> {
    let route = client.effective_route_envelope(model, chrono::Utc::now());
    let max_tokens = client.effective_max_output_tokens(&route.model);
    let input = CritiqueInput {
        claim,
        requirement: Some(requirement),
        focus: None,
        evidence: Vec::new(),
        no_code_evidence: true,
    };
    let run = VERIFY_ACTIVE
        .scope(
            (),
            run_critique(
                client,
                model,
                ReasoningEffort::Max,
                max_tokens,
                &input,
                origin,
                None,
                None,
            ),
        )
        .await?;
    if let Some(reason) = run.incomplete_stop_reason {
        return Err(ToolError::execution_failed(format!(
            "judge response incomplete: provider stop reason `{reason}`"
        )));
    }
    Ok(run.report)
}

/// Run one adversarial critic pass. Generic over [`LlmClient`] so tests can
/// drive it with `MockLlmClient` without a network call.
#[allow(clippy::too_many_arguments)]
async fn run_critique<C: LlmClient>(
    client: &C,
    model: &str,
    effort: ReasoningEffort,
    max_tokens: u32,
    input: &CritiqueInput,
    origin: Option<crate::cost_status::NativeUsageOrigin>,
    limit: Option<std::time::Duration>,
    cancel_token: Option<&tokio_util::sync::CancellationToken>,
) -> Result<CritiqueRun, ToolError> {
    if cancel_token.is_some_and(tokio_util::sync::CancellationToken::is_cancelled) {
        return Err(ToolError::cancelled("verify critic request cancelled"));
    }
    let prompt = build_critic_prompt(input, DEFAULT_MAX_EVIDENCE_CHARS);
    let request = build_critic_request(model, effort, max_tokens, prompt);
    let (response, _source_record) = super::review_core::accounted_model_call(
        client,
        request,
        origin,
        crate::cost_status::UsageSpendOwner::Auxiliary,
        false,
        limit,
        cancel_token,
    )
    .await
    .map_err(|error| match error.downcast::<ToolError>() {
        Ok(error) => error,
        Err(error) => ToolError::execution_failed(format!("verify critic request failed: {error}")),
    })?;
    let incomplete_stop_reason =
        codewhale_models::is_incomplete_stop_reason(response.stop_reason.as_deref()).then(|| {
            codewhale_models::stop_reason_detail(response.stop_reason.as_deref()).to_string()
        });
    let text = extract_text(&response.content);
    Ok(CritiqueRun {
        report: CritiqueReport::from_model_text(&text),
        incomplete_stop_reason,
    })
}

/// Build the critic's outgoing request. `tools` is always `None` so the critic
/// cannot invoke any tools, and `reasoning_effort` is set explicitly so it runs
/// elevated regardless of the session tier.
fn build_critic_request(
    model: &str,
    effort: ReasoningEffort,
    max_tokens: u32,
    prompt: String,
) -> MessageRequest {
    MessageRequest {
        model: model.to_string(),
        messages: vec![Message {
            role: Role::User,
            content: vec![ContentBlock::Text {
                text: prompt,
                cache_control: None,
            }],
        }],
        // Route-effective allowance: elevated reasoning shares the output
        // budget on thinking routes, so a small fixed cap here truncates the
        // critique before the JSON starts.
        max_tokens,
        system: Some(SystemPrompt::Text(CRITIC_SYSTEM_PROMPT.to_string())),
        tools: None,
        tool_choice: None,
        metadata: None,
        thinking: None,
        // Test-time compute: elevated reasoning, independent of session tier.
        reasoning_effort: Some(clamp_to_elevated(effort).as_setting().to_string()),
        stream: Some(false),
        // Route parity with ordinary turns: no sampling params, so every
        // provider's own defaults apply and fixed-sampling routes don't reject.
        temperature: None,
        top_p: None,
        safety_check: None,
        title: None,
    }
}

fn build_critic_prompt(input: &CritiqueInput, max_chars: usize) -> String {
    let mut out = String::new();
    out.push_str("CLAIM (to be refuted):\n");
    out.push_str(&input.claim);
    out.push('\n');

    if let Some(req) = &input.requirement {
        out.push_str("\nORIGINAL REQUIREMENT (verify the change against THIS):\n");
        out.push_str(req);
        out.push('\n');
    }
    if let Some(focus) = &input.focus {
        out.push_str("\nFOCUS (scrutinize this in particular):\n");
        out.push_str(focus);
        out.push('\n');
    }

    // Evidence gets its own budget so the claim/requirement always survive.
    let header_len = out.len();
    let evidence_budget = max_chars.saturating_sub(header_len).max(1_000);

    out.push_str("\n=== EVIDENCE ===\n");
    if input.no_code_evidence {
        out.push_str(
            "No code diff or file contents were available. Critique the claim on its own terms, \
and explicitly note in your summary that you could not inspect the actual change.\n",
        );
    } else {
        let mut evidence_text = String::new();
        for block in &input.evidence {
            evidence_text.push_str("--- ");
            evidence_text.push_str(&block.label);
            evidence_text.push_str(" ---\n");
            evidence_text.push_str(&block.body);
            if !block.body.ends_with('\n') {
                evidence_text.push('\n');
            }
            evidence_text.push('\n');
        }
        out.push_str(&truncate_with_ellipsis(
            &evidence_text,
            evidence_budget,
            "\n...[evidence truncated]...\n",
        ));
    }
    out.push_str("=== END EVIDENCE ===\n\nRefute the claim. Return ONLY the JSON object.");
    out
}

/// Reasoning tiers below `High` defeat the purpose; clamp them up.
fn clamp_to_elevated(effort: ReasoningEffort) -> ReasoningEffort {
    match effort {
        ReasoningEffort::High | ReasoningEffort::Max => effort,
        // Off / Low / Medium / Auto → High (still elevated, provider-normalized
        // at the client boundary).
        _ => ReasoningEffort::High,
    }
}

fn extract_text(blocks: &[ContentBlock]) -> String {
    let mut out = String::new();
    for block in blocks {
        if let ContentBlock::Text { text, .. } = block {
            out.push_str(text);
        }
    }
    out
}

fn parse_report_json(raw: &str) -> Option<CritiqueReport> {
    serde_json::from_str::<CritiqueReport>(raw.trim()).ok()
}

/// Extract a JSON object from prose: prefer a fenced ```json block, else the
/// span from the first `{` to the last `}`.
fn extract_json_block(raw: &str) -> Option<&str> {
    if let Some(start) = raw.find("```json") {
        let after = &raw[start + "```json".len()..];
        if let Some(end) = after.find("```") {
            return Some(after[..end].trim());
        }
    }
    let start = raw.find('{')?;
    let end = raw.rfind('}')?;
    if end > start {
        Some(raw[start..=end].trim())
    } else {
        None
    }
}

fn normalize_severity(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "critical" | "crit" | "blocker" | "severe" => "critical",
        "high" | "major" | "important" => "high",
        "low" | "minor" | "nit" | "trivial" => "low",
        // Default unknown/empty to medium so a finding is never dropped, but is
        // also not over-escalated to serious.
        _ => "medium",
    }
    .to_string()
}

fn normalize_optional(value: Option<String>) -> Option<String> {
    value
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm_client::mock::MockLlmClient;
    use codewhale_models::Usage;

    fn text_response(model: &str, body: &str) -> codewhale_models::MessageResponse {
        codewhale_models::MessageResponse {
            tool_projection_warning: None,
            id: "msg_test".to_string(),
            r#type: "message".to_string(),
            role: "assistant".to_string(),
            content: vec![ContentBlock::Text {
                text: body.to_string(),
                cache_control: None,
            }],
            model: model.to_string(),
            stop_reason: Some("stop".to_string()),
            stop_sequence: None,
            container: None,
            usage: Usage::default(),
            title: None,
            stop_details: None,
            refusal: None,
        }
    }

    fn planted_bug_input() -> CritiqueInput {
        CritiqueInput {
            claim: "average() now correctly computes the mean for any input slice".to_string(),
            requirement: Some("Must not panic on empty input.".to_string()),
            focus: None,
            evidence: vec![EvidenceBlock {
                label: "git diff (working tree)".to_string(),
                body: "+fn average(xs: &[f64]) -> f64 {\n+    xs.iter().sum::<f64>() / xs.len() as f64\n+}\n"
                    .to_string(),
            }],
            no_code_evidence: false,
        }
    }

    #[test]
    fn critic_request_is_elevated_and_toolless() {
        let req = build_critic_request("m", ReasoningEffort::Low, 65_536, "prompt".to_string());
        assert_eq!(
            req.reasoning_effort.as_deref(),
            Some("high"),
            "Low must clamp up to elevated reasoning"
        );
        assert!(
            req.tools.is_none(),
            "critic must be given NO tools — this is the structural recursion guard"
        );
        assert_eq!(
            req.max_tokens, 65_536,
            "critic must use the route-effective allowance it was handed"
        );
        assert_eq!(req.temperature, None, "no sampling params on the wire");
        assert_eq!(req.top_p, None, "no sampling params on the wire");

        let req_max = build_critic_request("m", ReasoningEffort::Max, 65_536, "prompt".to_string());
        assert_eq!(req_max.reasoning_effort.as_deref(), Some("max"));
        assert!(req_max.tools.is_none());
    }

    #[tokio::test]
    async fn critic_surfaces_planted_bug() {
        let mock = MockLlmClient::new(vec![]);
        mock.push_message_response(text_response(
            "mock-critic",
            r#"{
              "verdict": "refuted",
              "summary": "average() divides by len() with no empty-slice guard.",
              "findings": [
                {
                  "severity": "critical",
                  "issue": "Divide-by-zero / NaN when xs is empty; violates the no-panic requirement.",
                  "evidence": "average(): xs.len() as f64 is 0 for empty input",
                  "suggested_fix": "Return 0.0 or Option::None when xs.is_empty()."
                }
              ],
              "unresolved_risk": true
            }"#,
        ));

        let run = run_critique(
            &mock,
            "mock-critic",
            ReasoningEffort::Max,
            65_536,
            &planted_bug_input(),
            None,
            None,
            None,
        )
        .await
        .expect("critique runs");

        assert_eq!(run.report.verdict, "refuted");
        assert!(run.report.unresolved_risk);
        assert_eq!(run.report.findings.len(), 1);
        assert_eq!(run.report.findings[0].severity, "critical");
        assert!(
            run.report.findings[0]
                .issue
                .to_lowercase()
                .contains("empty"),
            "finding should name the empty-input defect"
        );
        assert_eq!(run.report.highest_severity(), "critical");

        let sent = mock.last_request().expect("request captured");
        assert_eq!(sent.reasoning_effort.as_deref(), Some("max"));
        assert!(sent.tools.is_none());
        let prompt = match &sent.messages[0].content[0] {
            ContentBlock::Text { text, .. } => text.clone(),
            _ => panic!("expected text content"),
        };
        assert!(prompt.contains("CLAIM"));
        assert!(prompt.contains("Must not panic on empty input"));
        assert!(prompt.contains("average("));
    }

    #[tokio::test]
    async fn unstructured_critic_output_is_unresolved_risk() {
        let mock = MockLlmClient::new(vec![]);
        mock.push_message_response(text_response("m", "I think it looks fine, ship it."));
        let run = run_critique(
            &mock,
            "m",
            ReasoningEffort::High,
            65_536,
            &planted_bug_input(),
            None,
            None,
            None,
        )
        .await
        .expect("runs");
        assert_eq!(run.report.verdict, "uncertain");
        assert!(run.report.unresolved_risk);
    }

    #[test]
    fn upheld_with_serious_finding_is_downgraded_to_refuted() {
        let report = CritiqueReport::from_model_text(
            r#"{"verdict":"upheld","summary":"looks ok","findings":[{"severity":"high","issue":"missing null check"}],"unresolved_risk":false}"#,
        );
        assert_eq!(report.verdict, "refuted");
        assert!(report.unresolved_risk);
    }

    #[test]
    fn upheld_with_medium_finding_flags_unresolved_risk() {
        let report = CritiqueReport::from_model_text(
            r#"{"verdict":"upheld","summary":"seems fine","findings":[{"severity":"medium","issue":"unhandled empty-input case"}],"unresolved_risk":false}"#,
        );
        assert!(
            report.unresolved_risk,
            "a medium finding must force unresolved_risk=true"
        );
        assert_ne!(
            report.verdict, "upheld",
            "cannot remain 'upheld' with an open medium finding"
        );
        assert_eq!(
            report.verdict, "uncertain",
            "medium (not serious) downgrades upheld to uncertain, not refuted"
        );
    }

    #[test]
    fn upheld_with_only_low_finding_stays_upheld() {
        let report = CritiqueReport::from_model_text(
            r#"{"verdict":"upheld","summary":"clean","findings":[{"severity":"low","issue":"nit: rename variable"}],"unresolved_risk":false}"#,
        );
        assert_eq!(report.verdict, "upheld");
        assert!(!report.unresolved_risk);
    }

    #[test]
    fn parses_fenced_json_block() {
        let raw = "Here is my critique:\n```json\n{\"verdict\":\"refuted\",\"summary\":\"s\",\"findings\":[],\"unresolved_risk\":true}\n```\nDone.";
        let report = CritiqueReport::from_model_text(raw);
        assert_eq!(report.verdict, "refuted");
        assert!(report.unresolved_risk);
    }

    #[test]
    fn severity_normalization() {
        assert_eq!(normalize_severity("BLOCKER"), "critical");
        assert_eq!(normalize_severity("Major"), "high");
        assert_eq!(normalize_severity("nit"), "low");
        assert_eq!(normalize_severity("weird"), "medium");
        assert_eq!(normalize_severity(""), "medium");
    }
}
