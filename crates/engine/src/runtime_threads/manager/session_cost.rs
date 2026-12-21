const SUMMATION_ORDER_TOLERANCE: f64 = 1e-12;

fn covers_sources(total: f64, sources: f64, peak: f64) -> bool {
    let scale = if peak.is_finite() {
        total.max(peak)
    } else {
        total
    };
    total.is_finite()
        && sources.is_finite()
        && total >= 0.0
        && sources >= 0.0
        && total + f64::EPSILON.max(scale * SUMMATION_ORDER_TOLERANCE) >= sources
}

pub(crate) fn require_prior_spend(total: f64, prior: f64, peak: f64) -> std::io::Result<()> {
    if covers_sources(total, prior, peak) {
        return Ok(());
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        "usage projection is missing its prior monetary contribution",
    ))
}

pub(super) fn merge_legacy(
    total: &mut f64,
    old: f64,
    all: f64,
    current: f64,
    peak: f64,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        covers_sources(*total, old, peak) && covers_sources(all, current, all),
        "session cost has no exact legacy/source decomposition"
    );
    *total = (*total - old).max((all - current).max(0.0)) + old;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::merge_legacy;

    #[test]
    fn reordered_source_costs_do_not_block_a_session_save() {
        let mut saved = (0.1_f64 + 0.4) + 1.8;
        let by_source = (0.1_f64 + 1.8) + 0.4;
        assert_eq!(saved.next_up(), by_source);
        merge_legacy(&mut saved, by_source, 0.0, 0.0, 0.0).unwrap();
        assert_eq!(saved, by_source);
        merge_legacy(&mut saved, by_source, by_source, by_source, 0.0).unwrap();
        assert_eq!(saved, by_source);
    }

    #[test]
    fn reordered_runtime_costs_preserve_legacy_spend() {
        let mut saved = 3.25;
        let runtime = 2.3_f64;
        merge_legacy(&mut saved, 2.0, runtime, runtime.next_up(), 0.0).unwrap();
        assert_eq!(saved, 3.25);
        merge_legacy(&mut saved, 2.0, 5.0, 3.0, 0.0).unwrap();
        assert_eq!(saved, 4.0);
    }

    #[test]
    fn many_reordered_source_costs_do_not_block_a_session_save() {
        let costs: Vec<f64> = (0..27)
            .map(|turn| f64::from((turn * 37) % 101 + 1) * 0.0131)
            .collect();
        let mut saved = costs.iter().fold(0.0_f64, |total, cost| total + cost);
        let by_source = costs.iter().rev().fold(0.0_f64, |total, cost| total + cost);
        assert!(by_source > saved.next_up().next_up());
        merge_legacy(&mut saved, by_source, 0.0, 0.0, 0.0).unwrap();
        assert_eq!(saved, by_source);
    }

    #[test]
    fn inconsistent_costs_still_block_publication() {
        let mut saved = 2.3_f64;
        let larger = saved + 1e-9;
        assert!(merge_legacy(&mut saved, larger, 0.0, 0.0, 0.0).is_err());
        assert!(merge_legacy(&mut saved, 0.0, 2.3, larger, 0.0).is_err());
        assert!(merge_legacy(&mut saved, 2.4, 0.0, 0.0, 0.0).is_err());
        assert_eq!(saved, 2.3);
    }

    #[test]
    fn small_amounts_keep_the_existing_absolute_tolerance() {
        let mut saved = 0.25;
        let sources = saved + f64::EPSILON;
        merge_legacy(&mut saved, sources, 0.0, 0.0, 0.0).unwrap();
        assert_eq!(saved, sources);
    }

    #[test]
    fn the_allowance_scales_with_the_total_and_keeps_its_floor() {
        assert!(super::covers_sources(1000.0, 1000.0 + 5e-10, 0.0));
        assert!(!super::covers_sources(1000.0, 1000.0 + 2e-9, 0.0));
        assert!(super::covers_sources(0.0, f64::EPSILON, 0.0));
        assert!(!super::covers_sources(0.0, 2.0 * f64::EPSILON, 0.0));
    }

    #[test]
    fn a_large_cost_corrected_to_zero_does_not_block_a_session_save() {
        let (large, small) = (40.0_f64, 0.001_f64);
        let peak = large + small;
        let mut saved = peak - large;
        assert!(!super::covers_sources(saved, small, saved));
        merge_legacy(&mut saved, small, 0.0, 0.0, peak).unwrap();
        assert_eq!(saved, small);
    }

    #[test]
    fn a_high_peak_does_not_hide_a_real_deficit() {
        assert!(super::require_prior_spend(0.001, 0.001 + 5e-10, 1000.0).is_ok());
        assert!(super::require_prior_spend(0.001, 0.001 + 2e-9, 1000.0).is_err());
        for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(super::require_prior_spend(0.0, 1e-9, invalid).is_err());
        }
    }

    #[test]
    fn invalid_amounts_fail_even_at_the_finite_limit() {
        for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0] {
            assert!(!super::covers_sources(invalid, 0.0, 0.0));
            assert!(!super::covers_sources(f64::MAX, invalid, 0.0));
        }
        assert!(!super::covers_sources(f64::MAX / 2.0, f64::MAX, 0.0));
    }
}
