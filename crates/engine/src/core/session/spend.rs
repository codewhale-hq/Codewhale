use super::SessionUsage;
use crate::cost_status::RuntimeUsageRecord;
use crate::llm_client::ProviderUsageCoverage;
use crate::pricing::{CostEstimate, format_cost_estimate};
use codewhale_config::pricing::CostCurrency;

#[derive(Debug, Clone, Default)]
pub(super) struct SessionSpend {
    covered_tokens: u64,
    estimate: CostEstimate,
    usd_missing: bool,
    cny_missing: bool,
}

impl SessionUsage {
    pub(crate) fn record_batch_spend(&mut self, batch: &crate::cost_status::RuntimeUsageBatch) {
        if batch.dropped_records != 0 || !batch.drop_records.is_empty() {
            self.spend.mark_incomplete();
            return;
        }
        for record in &batch.records {
            self.record_spend(Some(record));
        }
    }

    pub(crate) fn record_spend(&mut self, record: Option<&RuntimeUsageRecord>) {
        let Some(record) = record else {
            self.spend.mark_incomplete();
            return;
        };
        if let Some(settlement) = &record.settlement {
            match settlement.coverage {
                ProviderUsageCoverage::Rejected | ProviderUsageCoverage::NotDispatched => return,
                ProviderUsageCoverage::Incomplete | ProviderUsageCoverage::Missing => {
                    self.spend.mark_incomplete();
                    return;
                }
                ProviderUsageCoverage::Reported => {}
            }
        }
        let usage = &record.usage.usage;
        let audit = record.usage.route.audit_frozen(usage);
        let Some(estimate) = audit.estimate else {
            self.spend.mark_incomplete();
            return;
        };
        self.spend.usd_missing |= !audit.usd_priced;
        self.spend.cny_missing |= !audit.cny_priced;
        self.spend.estimate.usd += estimate.usd;
        self.spend.estimate.cny += estimate.cny;
        self.spend.covered_tokens = self
            .spend
            .covered_tokens
            .saturating_add(u64::from(usage.input_tokens) + u64::from(usage.output_tokens));
    }

    pub(crate) fn known_spend_cost(&self) -> (Option<f64>, Option<f64>) {
        if self.spend.covered_tokens == 0 || !self.spend.estimate.is_finite_nonnegative() {
            return (None, None);
        }
        (
            (!self.spend.usd_missing).then_some(self.spend.estimate.usd),
            (!self.spend.cny_missing).then_some(self.spend.estimate.cny),
        )
    }

    pub(crate) fn absorb_compaction_spend(&mut self, source: &mut Self) {
        let delta = std::mem::take(&mut source.spend);
        self.spend.covered_tokens = self
            .spend
            .covered_tokens
            .saturating_add(delta.covered_tokens);
        self.spend.usd_missing |= delta.usd_missing;
        self.spend.cny_missing |= delta.cny_missing;
        self.spend.estimate.usd += delta.estimate.usd;
        self.spend.estimate.cny += delta.estimate.cny;
    }

    pub(crate) fn spend_line(&self) -> String {
        let tokens = self.input_tokens.saturating_add(self.output_tokens);
        let cost = self
            .spend
            .cost(tokens)
            .unwrap_or_else(|| "unknown".to_owned());
        format!("Session spend so far: {tokens} reported tokens, estimated cost {cost}.")
    }
}

impl SessionSpend {
    fn mark_incomplete(&mut self) {
        self.usd_missing = true;
        self.cny_missing = true;
    }

    fn cost(&self, tokens: u64) -> Option<String> {
        if tokens == 0 || tokens != self.covered_tokens || !self.estimate.is_finite_nonnegative() {
            return None;
        }
        let currency = if !self.usd_missing {
            CostCurrency::Usd
        } else if !self.cny_missing {
            CostCurrency::Cny
        } else {
            return None;
        };
        Some(format_cost_estimate(self.estimate, currency))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cost_status::{EffectiveRouteEnvelope, EffectiveRouteUsage};
    use codewhale_config::ProviderKind;
    use codewhale_models::Usage;

    #[test]
    fn frozen_rate_receipt_prices_reported_input_and_output_once() {
        let provider = ProviderKind::Deepseek;
        let base_url = provider.provider().default_base_url();
        let mut route = EffectiveRouteEnvelope::capture_observed(
            provider,
            provider.as_str(),
            "deepseek-v4-flash",
            Some(base_url),
            chrono::Utc::now(),
        );
        let models = serde_json::from_value::<
            Vec<codewhale_config::catalog::configured::ConfiguredModel>,
        >(serde_json::json!([{
            "provider": provider.as_str(),
            "base_url": base_url,
            "id": &route.model,
            "cost": {"input": 1.0, "output": 2.0}
        }]))
        .unwrap();
        route.provider_live_pricing =
            crate::provider_catalog_live::configured_dispatch_pricing_quote_at(
                &models,
                provider,
                &route.provider_identity,
                &route.model,
                base_url,
                u64::try_from(route.dispatched_at.timestamp()).unwrap(),
            );
        let usage = Usage {
            input_tokens: 100_000,
            output_tokens: 10_000,
            ..Default::default()
        };
        let mut session = SessionUsage::default();
        session.add(&usage);
        let record = RuntimeUsageRecord::legacy("primary", EffectiveRouteUsage { route, usage });
        session.record_spend(Some(&record));
        assert!(
            session
                .spend_line()
                .ends_with("110000 reported tokens, estimated cost $0.12.")
        );
        let mut meter = SessionUsage::default();
        meter.record_spend(Some(&record));
        session.add(&record.usage.usage);
        session.absorb_compaction_spend(&mut meter);
        session.absorb_compaction_spend(&mut meter);
        assert!(
            session
                .spend_line()
                .ends_with("220000 reported tokens, estimated cost $0.24.")
        );
        session.record_spend(None);
        assert!(session.spend_line().ends_with("estimated cost unknown."));
    }

    #[test]
    fn spend_needs_complete_coverage_and_one_currency() {
        let mut session = SessionUsage::default();
        assert!(session.spend_line().ends_with("cost unknown."));
        session.add(&Usage {
            input_tokens: 100,
            output_tokens: 20,
            ..Default::default()
        });
        session.spend.covered_tokens = 120;
        session.spend.estimate = CostEstimate {
            usd: 0.12,
            cny: 0.90,
        };
        assert!(
            session
                .spend_line()
                .contains("120 reported tokens, estimated cost $0.12")
        );
        session.spend.usd_missing = true;
        assert!(session.spend_line().contains("¥0.90"));
        session.spend.cny_missing = true;
        assert!(session.spend_line().ends_with("cost unknown."));
        session.spend.usd_missing = false;
        session.output_tokens += 1;
        assert!(session.spend_line().ends_with("cost unknown."));
    }

    #[test]
    fn known_spend_cost_keeps_each_missing_currency_unknown() {
        let mut session = SessionUsage::default();
        assert_eq!(session.known_spend_cost(), (None, None));
        session.spend.covered_tokens = 10;
        session.spend.estimate = CostEstimate {
            usd: 0.12,
            cny: 0.90,
        };
        assert_eq!(session.known_spend_cost(), (Some(0.12), Some(0.90)));
        session.spend.cny_missing = true;
        assert_eq!(session.known_spend_cost(), (Some(0.12), None));
        session.spend.usd_missing = true;
        assert_eq!(session.known_spend_cost(), (None, None));
    }

    #[test]
    fn unpriced_receipt_and_missing_usage_never_look_free() {
        let mut session = SessionUsage::default();
        let mut route = EffectiveRouteEnvelope::capture_observed(
            codewhale_config::ProviderKind::Custom,
            "custom",
            "unknown-price",
            None,
            chrono::Utc::now(),
        );
        route.provider_live_pricing = None;
        let usage = Usage {
            input_tokens: 90,
            output_tokens: 10,
            ..Default::default()
        };
        session.add(&usage);
        let record = RuntimeUsageRecord::legacy("unpriced", EffectiveRouteUsage { route, usage });
        session.record_spend(Some(&record));
        assert!(
            session
                .spend_line()
                .contains("100 reported tokens, estimated cost unknown")
        );
        assert!(session.spend.usd_missing && session.spend.cny_missing);
        session = SessionUsage::default();
        let mut meter = SessionUsage::default();
        meter.record_spend(Some(&record));
        session.add(&record.usage.usage);
        session.absorb_compaction_spend(&mut meter);
        assert!(
            session
                .spend_line()
                .ends_with("100 reported tokens, estimated cost unknown.")
        );
        assert!(session.spend.usd_missing && session.spend.cny_missing);
        session = SessionUsage::default();
        session.record_spend(None);
        assert!(session.spend.usd_missing && session.spend.cny_missing);
    }
}
