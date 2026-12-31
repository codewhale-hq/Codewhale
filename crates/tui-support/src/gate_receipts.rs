//! Transcript receipts for permission decisions nobody was prompted for.
//!
//! Auto-Review makes decisions a person would otherwise never see: the model
//! guardian allows or denies a held call, the deterministic policy blocks one,
//! or a hold that needs a person is denied instead of opening a modal. The
//! audit log keeps the full record; these one-line notes make the decision
//! and its stated reason visible in the transcript, the way a permission
//! prompt would have been.
//!
//! Proven-safe deterministic allows are deliberately silent (a routine read
//! is not news) — the same convention other harnesses use for rule-based
//! auto-approvals.

use std::borrow::Cow;

use codewhale_engine::core::events::{
    ToolGate, ToolGateReviewerEvidence, ToolGateVerdict, bounded_gate_reason,
};
use codewhale_localization::{Locale, MessageId, tr};

/// Longest tool name echoed into a receipt. Tool names are model-authored
/// text on some wire dialects, so they are bounded like every other field.
const MAX_TOOL_NAME_CHARS: usize = 64;

/// One transcript line for a [`codewhale_engine::core::events::Event::ToolGateDecision`].
#[must_use]
pub fn tool_gate_receipt(
    locale: Locale,
    tool_name: &str,
    gate: ToolGate,
    decision: ToolGateVerdict,
    risk: Option<&str>,
    reviewer_model: Option<&str>,
    reason: &str,
) -> String {
    let id = match (gate, decision) {
        (ToolGate::AutoReviewGuardian, ToolGateVerdict::Allowed) => {
            MessageId::AutoReviewReceiptGuardianAllowed
        }
        (ToolGate::AutoReviewGuardian, ToolGateVerdict::Denied) => {
            MessageId::AutoReviewReceiptGuardianDenied
        }
        (ToolGate::AutoReviewGuardian, ToolGateVerdict::Unavailable) => {
            MessageId::AutoReviewReceiptGuardianUnavailable
        }
        // The deterministic engine only surfaces blocks; an allow it proved
        // safe stays silent and an unavailable deterministic verdict does not
        // exist (the engine always answers).
        (
            ToolGate::AutoReviewDeterministic,
            ToolGateVerdict::Denied | ToolGateVerdict::Allowed | ToolGateVerdict::Unavailable,
        ) => MessageId::AutoReviewReceiptDeterministicBlocked,
    };
    let mut rendered = fill(
        tr(locale, id),
        tool_name,
        risk.unwrap_or("unknown"),
        &bounded_gate_reason(reason),
    );
    if gate == ToolGate::AutoReviewGuardian
        && let Some(model) = reviewer_model
            .map(bounded_gate_reason)
            .filter(|m| !m.is_empty())
    {
        rendered.push_str(&format!(" [reviewer: {model}]"));
    }
    rendered
}

#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn tool_gate_receipt_with_retry_info(
    locale: Locale,
    tool_name: &str,
    gate: ToolGate,
    decision: ToolGateVerdict,
    risk: Option<&str>,
    reviewer_model: Option<&str>,
    reviewer_evidence: Option<&ToolGateReviewerEvidence>,
    reason: &str,
    receipt_id: Option<&str>,
) -> String {
    let mut receipt = tool_gate_receipt(
        locale,
        tool_name,
        gate,
        decision,
        risk,
        reviewer_model,
        reason,
    );
    receipt.push_str(&reviewer_evidence_suffix(reviewer_evidence));
    if let Some(id) = receipt_id {
        let hint = tr(locale, MessageId::AutoReviewReceiptRetryHint)
            .replace("{id}", &bounded_gate_reason(id));
        receipt.push_str(". ");
        receipt.push_str(&hint);
    }
    receipt
}

fn reviewer_evidence_suffix(evidence: Option<&ToolGateReviewerEvidence>) -> String {
    let Some(evidence) = evidence else {
        return String::new();
    };
    let mut parts = Vec::new();
    if let Some(confidence) = evidence
        .confidence
        .filter(|value| value.is_finite() && (0.0..=1.0).contains(value))
    {
        parts.push(format!("confidence {confidence:.2}"));
    }
    if let Some(usage) = &evidence.usage {
        parts.push(format!(
            "usage {} in + {} out",
            usage.input_tokens, usage.output_tokens
        ));
    }
    if let Some(cost) = evidence.provider_cost_usd.as_deref() {
        parts.push(format!("cost {} USD", bounded_gate_reason(cost)));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!(" [{}]", parts.join("; "))
    }
}

#[must_use]
pub fn auto_review_paused_receipt(locale: Locale, reason: &str) -> String {
    tr(locale, MessageId::AutoReviewPausedReceipt).replace("{reason}", &bounded_gate_reason(reason))
}

/// The `tool.gate.decision` record `audit.log` keeps for the same decision.
/// The reason goes through the secret redactor: a reviewer's rationale can
/// quote the command it judged. The caller adds `session_id`.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn tool_gate_audit_record(
    agent_id: Option<&str>,
    tool_id: &str,
    tool_name: &str,
    gate: ToolGate,
    decision: ToolGateVerdict,
    risk: Option<&str>,
    reviewer_model: Option<&str>,
    reason: &str,
) -> serde_json::Value {
    serde_json::json!({
        "agent_id": agent_id,
        "tool_id": tool_id,
        "tool_name": tool_name,
        "gate": gate.as_str(),
        "decision": decision.as_str(),
        "risk": risk,
        "reviewer_model": reviewer_model,
        "reason": codewhale_sanitize::redact::redact_secrets(reason),
    })
}

#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn tool_gate_audit_record_with_metadata(
    agent_id: Option<&str>,
    tool_id: &str,
    tool_name: &str,
    gate: ToolGate,
    decision: ToolGateVerdict,
    risk: Option<&str>,
    reviewer_model: Option<&str>,
    reason: &str,
    rule: Option<&str>,
    receipt_id: Option<&str>,
    call_digest: Option<&str>,
    action_summary: Option<&str>,
    reviewer_evidence: Option<&ToolGateReviewerEvidence>,
) -> serde_json::Value {
    let mut record = tool_gate_audit_record(
        agent_id,
        tool_id,
        tool_name,
        gate,
        decision,
        risk,
        reviewer_model,
        reason,
    );
    if let Some(rule) = rule {
        record["rule"] = serde_json::json!(rule);
    }
    if let Some(receipt_id) = receipt_id {
        record["receipt_id"] = serde_json::json!(receipt_id);
    }
    if let Some(call_digest) = call_digest {
        record["call_digest"] = serde_json::json!(call_digest);
    }
    if let Some(action_summary) = action_summary {
        record["action_summary"] =
            serde_json::json!(codewhale_sanitize::redact::redact_secrets(action_summary));
    }
    if let Some(evidence) = reviewer_evidence {
        record["reviewer_kind"] = serde_json::json!("decision");
        if let Some(confidence) = evidence.confidence {
            record["confidence"] = serde_json::json!(confidence);
        }
        if let Some(usage) = &evidence.usage {
            record["usage"] = serde_json::json!({
                "input_tokens": usage.input_tokens,
                "output_tokens": usage.output_tokens,
            });
        }
        if let Some(cost) = &evidence.provider_cost_usd {
            record["provider_cost_usd"] = serde_json::json!(cost);
        }
    }
    record
}

/// The receipt for a safety-floor hold that Auto-Review denied without
/// pausing (the posture never opens a prompt).
#[must_use]
pub fn auto_review_held_receipt(locale: Locale, tool_name: &str) -> String {
    fill(
        tr(locale, MessageId::AutoReviewReceiptHeld),
        tool_name,
        "",
        "",
    )
}

fn fill(template: Cow<'static, str>, tool_name: &str, risk: &str, reason: &str) -> String {
    template
        .replace("{tool}", &bounded_tool_name(tool_name))
        .replace("{risk}", risk)
        .replace("{reason}", reason)
}

fn bounded_tool_name(tool_name: &str) -> String {
    let cleaned = bounded_gate_reason(tool_name);
    if cleaned.chars().count() <= MAX_TOOL_NAME_CHARS {
        return cleaned;
    }
    let mut out: String = cleaned.chars().take(MAX_TOOL_NAME_CHARS - 1).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_audit_record_names_the_gate_and_redacts_the_reason() {
        let record = tool_gate_audit_record(
            None,
            "call-1",
            "bash",
            ToolGate::AutoReviewDeterministic,
            ToolGateVerdict::Denied,
            None,
            None,
            "blocked `curl -H 'Authorization: Bearer sk-live-abcdefghijklmnopqrstuv' x`",
        );
        assert_eq!(record["gate"], "auto_review_deterministic");
        assert_eq!(record["decision"], "denied");
        assert_eq!(record["tool_id"], "call-1");
        let reason = record["reason"].as_str().expect("reason");
        assert!(
            !reason.contains("sk-live-abcdefghijklmnopqrstuv"),
            "{reason}"
        );

        // Written where every other audit event goes.
        let home = tempfile::tempdir().expect("tempdir");
        codewhale_runtime::audit::log_sensitive_event_in(home.path(), "tool.gate.decision", record);
        let log = std::fs::read_to_string(home.path().join("audit.log")).expect("audit.log");
        assert!(log.contains("\"event\":\"tool.gate.decision\""), "{log}");
        assert!(
            log.contains("\"gate\":\"auto_review_deterministic\""),
            "{log}"
        );
    }

    #[test]
    fn guardian_allow_names_tool_risk_and_reason() {
        let line = tool_gate_receipt(
            Locale::En,
            "bash",
            ToolGate::AutoReviewGuardian,
            ToolGateVerdict::Allowed,
            Some("low"),
            None,
            "reads a log file inside the workspace",
        );
        assert_eq!(
            line,
            "Auto-Review allowed 'bash' (low risk, model guardian): reads a log file inside the workspace"
        );
    }

    #[test]
    fn guardian_deny_and_unavailable_are_distinct_receipts() {
        let denied = tool_gate_receipt(
            Locale::En,
            "bash",
            ToolGate::AutoReviewGuardian,
            ToolGateVerdict::Denied,
            Some("high"),
            None,
            "would push to a remote",
        );
        assert!(denied.starts_with("Auto-Review denied 'bash' (high risk, model guardian): "));
        let unavailable = tool_gate_receipt(
            Locale::En,
            "File",
            ToolGate::AutoReviewGuardian,
            ToolGateVerdict::Unavailable,
            None,
            None,
            "guardian request timed out",
        );
        assert!(unavailable.contains("could not review 'File' (guardian request timed out)"));
        assert!(
            unavailable.ends_with("denied, fail closed"),
            "{unavailable}"
        );
        assert!(!unavailable.contains("unknown risk"), "{unavailable}");
    }

    #[test]
    fn deterministic_block_receipt_names_the_policy() {
        let line = tool_gate_receipt(
            Locale::En,
            "bash",
            ToolGate::AutoReviewDeterministic,
            ToolGateVerdict::Denied,
            None,
            None,
            "publish-like command",
        );
        assert_eq!(
            line,
            "Auto-Review blocked 'bash' (deterministic policy): publish-like command"
        );
    }

    #[test]
    fn receipts_bound_and_defang_untrusted_reason_and_tool_text() {
        let long = "x".repeat(600);
        let line = tool_gate_receipt(
            Locale::En,
            "ba\u{1b}[31msh\n\u{202E}",
            ToolGate::AutoReviewGuardian,
            ToolGateVerdict::Denied,
            Some("medium"),
            None,
            &format!("evil\u{1b}]0;title\u{7}  {long}"),
        );
        assert!(!line.contains('\u{1b}'));
        assert!(!line.contains('\n'));
        assert!(!line.contains('\u{202E}'));
        assert!(!line.contains('\u{7}'));
        assert!(line.chars().count() < 340, "{}", line.chars().count());
    }

    #[test]
    fn held_receipt_is_localized_and_names_the_tool() {
        let en = auto_review_held_receipt(Locale::En, "write");
        assert!(en.starts_with("Auto-Review held 'write' without pausing"));
        let ja = auto_review_held_receipt(Locale::Ja, "write");
        assert!(ja.contains("'write'"));
        assert_ne!(ja, en);
    }

    #[test]
    fn every_shipped_pack_keeps_receipt_placeholders() {
        for locale in Locale::shipped_complete() {
            let line = tool_gate_receipt(
                *locale,
                "bash",
                ToolGate::AutoReviewGuardian,
                ToolGateVerdict::Allowed,
                Some("low"),
                None,
                "REASON-SENTINEL",
            );
            assert!(line.contains("'bash'"), "{locale:?}: {line}");
            assert!(line.contains("REASON-SENTINEL"), "{locale:?}: {line}");
            assert!(!line.contains('{'), "{locale:?}: {line}");
        }
    }

    #[test]
    fn guardian_receipt_and_audit_record_include_reviewer_model() {
        let allowed = tool_gate_receipt(
            Locale::En,
            "bash",
            ToolGate::AutoReviewGuardian,
            ToolGateVerdict::Allowed,
            Some("low"),
            Some("claude-sonnet-5-5"),
            "workspace test",
        );
        assert!(
            allowed.ends_with("[reviewer: claude-sonnet-5-5]"),
            "{allowed}"
        );

        let unavailable = tool_gate_receipt(
            Locale::En,
            "File",
            ToolGate::AutoReviewGuardian,
            ToolGateVerdict::Unavailable,
            None,
            Some("gpt-5.6"),
            "timed out",
        );
        assert!(unavailable.contains("[reviewer: gpt-5.6]"), "{unavailable}");

        let deterministic = tool_gate_receipt(
            Locale::En,
            "bash",
            ToolGate::AutoReviewDeterministic,
            ToolGateVerdict::Denied,
            None,
            Some("should-not-print"),
            "blocked",
        );
        assert!(!deterministic.contains("[reviewer:"), "{deterministic}");

        let audit = tool_gate_audit_record(
            None,
            "call-2",
            "bash",
            ToolGate::AutoReviewGuardian,
            ToolGateVerdict::Denied,
            Some("high"),
            Some("deepseek-v4-pro"),
            "blocked by reviewer",
        );
        assert_eq!(audit["reviewer_model"], "deepseek-v4-pro");
    }

    #[test]
    fn retry_receipt_includes_and_omits_retry_hint_cleanly() {
        let with_hint = tool_gate_receipt_with_retry_info(
            Locale::En,
            "bash",
            ToolGate::AutoReviewGuardian,
            ToolGateVerdict::Denied,
            Some("high"),
            Some("claude-sonnet-5-5"),
            None,
            "dangerous delete",
            Some("ar-7\x1b[2J"),
        );
        assert!(with_hint.contains("ar-7"), "{with_hint}");
        assert!(!with_hint.contains('\x1b'), "{with_hint}");
        assert!(
            with_hint.contains("/permissions blocked approve ar-7"),
            "{with_hint}"
        );

        let without_hint = tool_gate_receipt_with_retry_info(
            Locale::En,
            "bash",
            ToolGate::AutoReviewGuardian,
            ToolGateVerdict::Denied,
            Some("high"),
            None,
            None,
            "dangerous delete",
            None,
        );
        assert!(
            !without_hint.contains("/permissions blocked approve"),
            "{without_hint}"
        );
    }

    #[test]
    fn paused_receipt_renders_across_shipped_locales_without_controls() {
        for locale in Locale::shipped_complete() {
            let line =
                auto_review_paused_receipt(*locale, "\x1b[31m3 blocked actions in a row\x07");
            assert!(
                line.contains("3 blocked actions in a row"),
                "{locale:?}: {line}"
            );
            assert!(!line.contains('\x1b'), "{locale:?}: {line}");
            assert!(!line.contains('\x07'), "{locale:?}: {line}");
            assert!(!line.contains('{'), "{locale:?}: {line}");
        }
    }

    #[test]
    fn audit_record_with_metadata_redacts_secrets_and_sets_optional_fields() {
        let full = tool_gate_audit_record_with_metadata(
            Some("sub-1"),
            "call-9",
            "Bash",
            ToolGate::AutoReviewGuardian,
            ToolGateVerdict::Denied,
            Some("high"),
            Some("deepseek-v4-pro"),
            "held",
            Some("guardian"),
            Some("ar-3"),
            Some("digest-abc"),
            Some("curl -H 'Authorization: Bearer sk-secret1234567890abcdef'"),
            None,
        );
        assert_eq!(full["rule"], "guardian");
        assert_eq!(full["receipt_id"], "ar-3");
        assert_eq!(full["call_digest"], "digest-abc");
        assert_eq!(full["reviewer_model"], "deepseek-v4-pro");
        let summary = full["action_summary"].as_str().unwrap();
        assert!(!summary.contains("sk-secret1234567890abcdef"), "{summary}");

        let minimal = tool_gate_audit_record_with_metadata(
            None,
            "call-10",
            "Read",
            ToolGate::AutoReviewDeterministic,
            ToolGateVerdict::Denied,
            None,
            None,
            "blocked",
            None,
            None,
            None,
            None,
            None,
        );
        assert!(minimal.get("rule").is_none());
        assert!(minimal.get("receipt_id").is_none());
        assert!(minimal.get("call_digest").is_none());
        assert!(minimal.get("action_summary").is_none());
    }

    #[test]
    fn decision_reviewer_evidence_is_rendered_in_receipt_and_audit() {
        let evidence = ToolGateReviewerEvidence {
            confidence: Some(0.92),
            usage: Some(codewhale_models::Usage {
                input_tokens: 287,
                output_tokens: 20,
                ..codewhale_models::Usage::default()
            }),
            provider_cost_usd: Some("0.000012054".to_string()),
        };
        let receipt = tool_gate_receipt_with_retry_info(
            Locale::En,
            "bash",
            ToolGate::AutoReviewGuardian,
            ToolGateVerdict::Allowed,
            Some("low"),
            Some("jev-latest"),
            Some(&evidence),
            "decision model allowed the call (low risk, confidence 0.92)",
            None,
        );
        assert!(receipt.contains("[reviewer: jev-latest]"), "{receipt}");
        assert!(receipt.contains("[confidence 0.92;"), "{receipt}");
        assert!(receipt.contains("usage 287 in + 20 out"), "{receipt}");
        assert!(receipt.contains("cost 0.000012054 USD"), "{receipt}");

        let audit = tool_gate_audit_record_with_metadata(
            None,
            "call-11",
            "bash",
            ToolGate::AutoReviewGuardian,
            ToolGateVerdict::Allowed,
            Some("low"),
            Some("jev-latest"),
            "allowed",
            Some("guardian"),
            None,
            Some("digest"),
            Some("bash: ls"),
            Some(&evidence),
        );
        assert_eq!(audit["reviewer_model"], "jev-latest");
        assert_eq!(audit["reviewer_kind"], "decision");
        assert_eq!(audit["confidence"], 0.92);
        assert_eq!(audit["usage"]["input_tokens"], 287);
        assert_eq!(audit["usage"]["output_tokens"], 20);
        assert_eq!(audit["provider_cost_usd"], "0.000012054");
    }
}
