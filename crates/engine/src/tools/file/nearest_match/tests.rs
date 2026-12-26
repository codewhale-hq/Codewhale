use super::*;

#[test]
fn a_line_never_scores_above_its_ceiling() {
    let lines = [
        "let total = items.iter().map(|item| item.price).sum::<u64>();",
        "let total = items.iter().map(|item| item.cost).sum::<u32>();",
        "}",
        "fn ünïcödé(名前: &str) -> 名前 {",
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "zyxwvutsrqponmlkjihgfedcba",
        "let total = items.iter().map(|item| item.price * item.quantity + item.shipping_cost).filter(|cost| *cost > threshold).sum::<u64>();",
    ];
    for wanted in lines {
        let ceiling = RatioCeiling::new(wanted);
        for line in lines {
            let ratio = similar::TextDiff::from_chars(wanted, line).ratio();
            assert!(
                ceiling.of(line, &mut Vec::new()) >= ratio,
                "{wanted:?} / {line:?}"
            );
        }
        assert_eq!(ceiling.of(wanted, &mut Vec::new()), 1.0);
    }
}

#[test]
fn the_closest_region_wins_after_many_weaker_and_equal_lines() {
    let mut lines: Vec<String> = (0..200)
        .map(|index| format!("    unrelated_{index}(alpha, beta);"))
        .collect();
    lines.extend(std::iter::repeat_n(
        "    let count = value + 1;".to_string(),
        20,
    ));
    lines.insert(150, "    let count = values + 10;".to_string());
    lines.insert(151, "    return count;".to_string());
    let hint = nearest_match_hint(
        &lines.join("\n"),
        "    let count = values + 11;\n    return count;",
        false,
        false,
    );
    assert!(hint.starts_with("Closest match (lines 151-152,"), "{hint}");
}
