use crate::provider_catalog_live::reset_cache_for_test;
use codewhale_config::ProviderKind;

pub(super) struct CloudQuoteReset;
impl Drop for CloudQuoteReset {
    fn drop(&mut self) {
        codewhale_config::cloud_facts::overlay::clear();
        crate::provider_lake::clear_live_snapshot();
        reset_cache_for_test();
    }
}

pub(super) fn install_cloud_quote_fixture(
    channel: &str,
    provider: ProviderKind,
    version: u64,
    input: f64,
    now: u64,
) {
    use codewhale_config::cloud_facts::{
        CloudFactsState, CloudFactsStatus, FactsOrigin, ModelFact, PricingFact, ScopedFacts,
        overlay,
    };
    let ticket = overlay::configure(true, "cloud-quote-fixture").unwrap();
    assert!(overlay::publish(
        &ticket,
        Some(ScopedFacts {
            channel: channel.into(),
            facts_version: version,
            key_id: "cwf-test-only".into(),
            valid_until: Some(now + 60),
            models: vec![ModelFact {
                provider: provider.as_str().into(),
                id: "cloud-quote-fixture".into(),
                context_window: Some(16_384),
                pricing: Some(PricingFact {
                    input_per_m: Some(input),
                    output_per_m: Some(2.0),
                    cache_read_per_m: None,
                }),
                ..Default::default()
            }],
            ..Default::default()
        }),
        CloudFactsStatus {
            state: CloudFactsState::Verified {
                channel: channel.into(),
                facts_version: version,
                key_id: "cwf-test-only".into(),
                fetched_at: now,
                origin: FactsOrigin::LocalFile,
                stale: false,
                patches: 1,
                defaults: 0,
                announcements: 0,
            },
            ..Default::default()
        },
    ));
}
