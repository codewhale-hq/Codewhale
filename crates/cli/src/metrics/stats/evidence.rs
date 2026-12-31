use super::*;
use codewhale_engine::tool_inspection::PreparedInputEstimate;
use codewhale_runtime::hashing::sha256_hex;

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub(in crate::metrics) enum RequestComponents {
    Estimated(PreparedInputEstimate),
    Legacy {
        captured_at: DateTime<Utc>,
        tool_schema_json_bytes: usize,
    },
}

impl RequestComponents {
    fn timestamp(&self) -> DateTime<Utc> {
        match self {
            Self::Estimated(receipt) => receipt.prepared_at,
            Self::Legacy { captured_at, .. } => *captured_at,
        }
    }

    pub(super) fn line(&self) -> String {
        match self {
            Self::Estimated(receipt) => {
                let tokens = receipt.tokens;
                format!(
                    "estimated tokens {} total (system {}, tool schemas {}, history {}, tool results {}, reasoning {}, framing {})",
                    tokens.total(),
                    tokens.system,
                    tokens.tool_schemas,
                    tokens.history,
                    tokens.tool_results,
                    tokens.reasoning,
                    tokens.framing
                )
            }
            Self::Legacy {
                tool_schema_json_bytes,
                ..
            } => {
                format!(
                    "tool schemas {tool_schema_json_bytes} JSON bytes, token estimates unavailable"
                )
            }
        }
    }
}

impl Collector<'_> {
    pub(super) fn prepared(&mut self, components: RequestComponents) {
        if self.in_window(components.timestamp())
            && self
                .report
                .latest_prepared_request_components
                .as_ref()
                .is_none_or(|old| {
                    components.timestamp() > old.timestamp()
                        || (components.timestamp() == old.timestamp()
                            && matches!(old, RequestComponents::Legacy { .. }))
                })
        {
            self.report.latest_prepared_request_components = Some(components);
        }
    }

    pub(super) fn prepared_event(&mut self, mut event: RuntimeEventRecord) {
        let Some(snapshot) = event.payload.get("snapshot") else {
            return;
        };
        if snapshot.get("capture_source").and_then(Value::as_str)
            != Some("prepared model-client request")
        {
            return;
        }
        if event
            .payload
            .get("prepared_input")
            .is_some_and(|v| !v.is_null())
        {
            match serde_json::from_value(event.payload["prepared_input"].take()) {
                Ok(receipt) => self.prepared(RequestComponents::Estimated(receipt)),
                Err(_) => self.report.coverage.gap("prepared_input_unreadable"),
            }
        } else if snapshot.get("terminal").is_none_or(Value::is_null)
            && let Some(bytes) = snapshot
                .get("payload_json_bytes")
                .and_then(Value::as_u64)
                .and_then(|bytes| usize::try_from(bytes).ok())
        {
            self.prepared(RequestComponents::Legacy {
                captured_at: event.timestamp,
                tool_schema_json_bytes: bytes,
            });
        }
    }

    pub(super) fn finish_evidence(&mut self) -> Result<()> {
        if matches!(
            self.report.latest_prepared_request_components,
            Some(RequestComponents::Estimated(_))
        ) {
            self.report
                .coverage
                .unknown_fields
                .remove("latest prepared-request component capture");
        }
        let mut counts = BTreeMap::new();
        for (id, signature) in &self.failures {
            let Some((row, signature)) = self.tools.get(id).zip(signature.as_ref()) else {
                continue;
            };
            if row.identity_conflicted
                || row.outcome_conflicted
                || row.history_conflicted
                || row.outcome != Some(false)
            {
                continue;
            }
            let count = counts.entry(signature).or_insert(0_u64);
            checked_sum(count, 1)?;
            let report = self.report.tools.entry(row.name.clone()).or_default();
            report.most_frequent_exact_failure_count =
                report.most_frequent_exact_failure_count.max(Some(*count));
        }
        for (failed, retry) in &self.retries {
            if self.failures.get(failed).is_none_or(Option::is_none)
                || retry
                    .as_ref()
                    .and_then(|id| self.failures.get(id))
                    .is_some_and(Option::is_none)
            {
                continue;
            }
            let Some((first, second)) = retry
                .as_ref()
                .and_then(|id| self.tools.get(failed).zip(self.tools.get(id)))
            else {
                continue;
            };
            if first.name != second.name
                || first.outcome != Some(false)
                || [first, second].iter().any(|row| {
                    row.identity_conflicted
                        || row.outcome_conflicted
                        || row.history_conflicted
                        || row.outcome.is_none()
                })
            {
                continue;
            }
            let report = self.report.tools.entry(first.name.clone()).or_default();
            checked_sum(&mut report.exact_error_signature_retry_samples, 1)?;
            if second.outcome == Some(true) {
                checked_sum(&mut report.exact_error_signature_recoveries, 1)?;
            }
            report.exact_error_signature_recovery_rate = Some(
                report.exact_error_signature_recoveries as f64
                    / report.exact_error_signature_retry_samples as f64,
            );
            self.report
                .coverage
                .unknown_fields
                .remove("exact repeated-error signature/recovery linkage");
        }
        Ok(())
    }
}

struct Failure {
    execution: String,
    error: String,
}

#[derive(Default)]
pub(super) struct Transcript {
    pub(super) names: BTreeMap<String, String>,
    calls: BTreeMap<String, (String, Option<Failure>)>,
    failures: BTreeMap<String, Failure>,
}

impl Transcript {
    pub(super) fn boundary(&mut self, message: &Value) {
        if message.get("role").and_then(Value::as_str) == Some("user")
            && !message
                .get("content")
                .and_then(Value::as_array)
                .is_some_and(|blocks| {
                    !blocks.is_empty()
                        && blocks.iter().all(|block| {
                            block.get("type").and_then(Value::as_str) == Some("tool_result")
                        })
                })
        {
            self.calls.clear();
            self.failures.clear();
        }
    }

    pub(super) fn call(&mut self, execution: &str, block: &Value) -> Result<Option<String>> {
        let Some((name, input)) = block
            .get("name")
            .and_then(Value::as_str)
            .zip(block.get("input"))
        else {
            return Ok(None);
        };
        if name.trim().is_empty() || input.is_null() {
            return Ok(None);
        }
        let signature = sha256_hex(serde_json::to_vec(&(name, input))?);
        let prior = self.failures.remove(&signature);
        if execution.trim().is_empty() {
            return Ok(None);
        }
        self.calls
            .insert(execution.to_string(), (signature.clone(), prior));
        Ok(Some(signature))
    }

    pub(super) fn result(
        &mut self,
        collector: &mut Collector<'_>,
        execution: &str,
        outcome: Option<bool>,
        content: Option<&str>,
    ) -> Result<()> {
        let Some((signature, prior)) = self.calls.remove(execution) else {
            return Ok(());
        };
        let key = usage_source_fingerprint(execution);
        let error = content
            .filter(|text| outcome == Some(false) && !text.trim().is_empty())
            .map(sha256_hex);
        if let Some(prior) = prior
            && prior.execution != key
        {
            let next = (outcome == Some(true) || error.as_ref() == Some(&prior.error))
                .then(|| key.clone());
            if let Some(existing) = collector.retries.get_mut(&prior.execution) {
                if *existing != next {
                    *existing = None;
                }
            } else if collector.retain(&(&prior.execution, &next))? {
                collector.retries.insert(prior.execution, next);
            }
        }
        if let Some(error) = error {
            let fingerprint = sha256_hex(format!("{signature}{error}"));
            if let Some(existing) = collector.failures.get_mut(&key) {
                if existing.as_ref() != Some(&fingerprint) {
                    *existing = None;
                }
            } else if collector.retain(&(&key, &fingerprint))? {
                collector.failures.insert(key.clone(), Some(fingerprint));
            }
            self.failures.insert(
                signature,
                Failure {
                    execution: key,
                    error,
                },
            );
        }
        Ok(())
    }
}
