fn covers_sources(total: f64, sources: f64) -> bool {
    total.is_finite()
        && sources.is_finite()
        && total >= 0.0
        && sources >= 0.0
        && (total + f64::EPSILON >= sources || total.next_up() >= sources)
}

pub(super) fn merge_legacy(
    total: &mut f64,
    old: f64,
    all: f64,
    current: f64,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        covers_sources(*total, old) && covers_sources(all, current),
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
        merge_legacy(&mut saved, by_source, 0.0, 0.0).unwrap();
        assert_eq!(saved, by_source);
        merge_legacy(&mut saved, by_source, by_source, by_source).unwrap();
        assert_eq!(saved, by_source);
    }

    #[test]
    fn reordered_runtime_costs_preserve_legacy_spend() {
        let mut saved = 3.25;
        let runtime = 2.3_f64;
        merge_legacy(&mut saved, 2.0, runtime, runtime.next_up()).unwrap();
        assert_eq!(saved, 3.25);
        merge_legacy(&mut saved, 2.0, 5.0, 3.0).unwrap();
        assert_eq!(saved, 4.0);
    }

    #[test]
    fn inconsistent_costs_still_block_publication() {
        let mut saved = 2.3_f64;
        let larger = saved.next_up().next_up();
        assert!(merge_legacy(&mut saved, larger, 0.0, 0.0).is_err());
        assert!(merge_legacy(&mut saved, 0.0, 2.3, larger).is_err());
        assert!(merge_legacy(&mut saved, 2.4, 0.0, 0.0).is_err());
        assert_eq!(saved, 2.3);
    }

    #[test]
    fn small_amounts_keep_the_existing_absolute_tolerance() {
        let mut saved = 0.25;
        let sources = saved + f64::EPSILON;
        merge_legacy(&mut saved, sources, 0.0, 0.0).unwrap();
        assert_eq!(saved, sources);
    }

    #[test]
    fn invalid_amounts_fail_even_at_the_finite_limit() {
        for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0] {
            assert!(!super::covers_sources(invalid, 0.0));
            assert!(!super::covers_sources(f64::MAX, invalid));
        }
    }
}
