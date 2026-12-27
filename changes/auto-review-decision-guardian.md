---
section: Added
issues: #7962
---
Auto-Review can opt into a System One decision-model guardian with `[auto_review.decision]` (`provider`, `model`, optional `base_url`, `api_key_env`, `min_confidence`, `timeout_secs`) while the text reviewer stays the default. Decision answers map to the existing allow/deny outcomes, fail closed on missing, malformed, abstained, or low-confidence answers, and record reviewer confidence and usage in audit events and receipts.
