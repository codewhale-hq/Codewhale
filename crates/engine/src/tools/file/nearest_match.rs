use std::cmp::Ordering;

struct RatioCeiling {
    chars: usize,
    words: usize,
    positions: Vec<u64>,
}

impl RatioCeiling {
    fn new(wanted: &str) -> Self {
        let chars = wanted.chars().count();
        let words = chars.div_ceil(64);
        let mut positions = vec![0; 256 * words];
        for (index, ch) in wanted.chars().enumerate() {
            positions[ch as usize % 256 * words + index / 64] |= 1 << (index % 64);
        }
        Self {
            chars,
            words,
            positions,
        }
    }

    fn of(&self, line: &str, unmatched: &mut Vec<u64>) -> f32 {
        unmatched.clear();
        unmatched.resize(self.words, u64::MAX);
        let mut chars = 0;
        for ch in line.chars() {
            chars += 1;
            let row = ch as usize % 256 * self.words;
            let mut carry = false;
            for (word, positions) in unmatched.iter_mut().zip(&self.positions[row..]) {
                let (sum, over) = word.overflowing_add(*word & positions);
                let (sum, over_carry) = sum.overflowing_add(u64::from(carry));
                carry = over || over_carry;
                *word = sum | (*word & !positions);
            }
        }
        let shared: u32 = unmatched.iter().map(|word| word.count_zeros()).sum();
        2.0 * shared as f32 / (self.chars + chars) as f32
    }
}

fn best_first(a: &(f32, usize), b: &(f32, usize)) -> Ordering {
    b.0.total_cmp(&a.0).then(a.1.cmp(&b.1))
}

/// The file region most like a search that did not match (#6542), with
/// 1-based line numbers and a note on whitespace / line-ending differences,
/// so the next edit can copy the real text instead of re-reading the file.
pub(super) fn nearest_match_hint(
    contents: &str,
    search: &str,
    file_has_crlf: bool,
    search_has_cr: bool,
) -> String {
    const MAX_ANCHORS: usize = 8;
    const MAX_SCANNED_LINES: usize = 50_000;
    const MAX_EXCERPT_LINES: usize = 12;
    const MAX_EXCERPT_LINE_LEN: usize = 200;
    const MIN_SCORE: f32 = 0.5;

    let line_ratio = |a: &str, b: &str| -> f32 {
        let (a, b) = (a.trim(), b.trim());
        if a == b {
            1.0
        } else {
            similar::TextDiff::from_chars(a, b).ratio()
        }
    };
    let file_lines: Vec<&str> = contents.lines().take(MAX_SCANNED_LINES).collect();
    let search_lines: Vec<&str> = search.lines().collect();
    let Some(anchor) = search_lines.iter().position(|line| !line.trim().is_empty()) else {
        return String::new();
    };
    let window = search_lines.len().min(file_lines.len()).max(1);

    let mut anchor_indices = vec![anchor];
    if let Some(longest) = search_lines
        .iter()
        .enumerate()
        .filter(|(idx, line)| *idx != anchor && !line.trim().is_empty())
        .max_by_key(|(_, line)| line.trim().len())
        .map(|(idx, _)| idx)
    {
        anchor_indices.push(longest);
    }

    let mut candidate_starts = std::collections::BTreeSet::new();
    for anchor_idx in anchor_indices {
        let wanted = search_lines[anchor_idx].trim();
        let ceiling = RatioCeiling::new(wanted);
        let mut unmatched = Vec::new();
        let mut lines: Vec<(f32, usize)> = file_lines
            .iter()
            .enumerate()
            .skip(anchor_idx)
            .filter(|(_, line)| !line.trim().is_empty())
            .map(|(index, line)| (ceiling.of(line.trim(), &mut unmatched), index - anchor_idx))
            .collect();
        lines.sort_by(best_first);
        let mut anchors: Vec<(f32, usize)> = Vec::with_capacity(MAX_ANCHORS + 1);
        for line in lines {
            if anchors.len() == MAX_ANCHORS && best_first(&anchors[MAX_ANCHORS - 1], &line).is_lt()
            {
                break;
            }
            let start = line.1;
            let anchor = (line_ratio(wanted, file_lines[start + anchor_idx]), start);
            let rank = anchors.partition_point(|kept| best_first(kept, &anchor).is_lt());
            anchors.insert(rank, anchor);
            anchors.truncate(MAX_ANCHORS);
        }
        candidate_starts.extend(anchors.into_iter().map(|(_, start)| start));
    }
    let best = candidate_starts
        .into_iter()
        .map(|start| {
            let end = (start + window).min(file_lines.len());
            let score = search_lines
                .iter()
                .zip(&file_lines[start..end])
                .map(|(want, have)| line_ratio(want, have))
                .sum::<f32>()
                / window as f32;
            (score, start, end)
        })
        .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)));

    let mut notes = Vec::new();
    if search_has_cr && !file_has_crlf {
        notes.push(
            "the search contains carriage returns (CRLF) but the file uses LF line endings"
                .to_string(),
        );
    }
    let Some((score, start, end)) = best.filter(|(score, ..)| *score >= MIN_SCORE) else {
        let mut hint = String::from("No similar region found in the file.\n");
        for note in notes {
            hint.push_str(&format!("Note: {note}.\n"));
        }
        return hint;
    };
    let region = &file_lines[start..end];
    if let Some(offset) = search_lines
        .iter()
        .zip(region.iter())
        .position(|(want, have)| want != have)
    {
        notes.push(format!(
            "first differing line is line {}",
            start + offset + 1
        ));
    }
    let strip_trailing = |lines: &[&str]| -> Vec<String> {
        lines
            .iter()
            .map(|line| line.trim_end().to_string())
            .collect()
    };
    let collapse = |lines: &[&str]| -> String {
        lines
            .iter()
            .flat_map(|line| line.split_whitespace())
            .collect::<Vec<_>>()
            .join(" ")
    };
    if strip_trailing(region) == strip_trailing(&search_lines) {
        notes.push("the closest region differs only in trailing whitespace".to_string());
    } else if collapse(region) == collapse(&search_lines) {
        let tabs = |lines: &[&str]| lines.iter().any(|line| line.starts_with('\t'));
        if tabs(region) != tabs(&search_lines) {
            notes
                .push("the closest region differs only in whitespace (tabs vs spaces)".to_string());
        } else {
            notes.push("the closest region differs only in whitespace".to_string());
        }
    }
    if file_has_crlf {
        notes.push("the file uses CRLF line endings; LF in the search is fine".to_string());
    }

    let width = end.to_string().len();
    let mut hint = format!(
        "Closest match (lines {}-{}, {:.0}% similar):\n",
        start + 1,
        end,
        score * 100.0
    );
    for (offset, line) in region.iter().take(MAX_EXCERPT_LINES).enumerate() {
        let mut shown: String = line.chars().take(MAX_EXCERPT_LINE_LEN).collect();
        if line.chars().count() > MAX_EXCERPT_LINE_LEN {
            shown.push_str("...");
        }
        hint.push_str(&format!("{:>width$}\t{shown}\n", start + offset + 1));
    }
    if region.len() > MAX_EXCERPT_LINES {
        hint.push_str(&format!(
            "... ({} more lines)\n",
            region.len() - MAX_EXCERPT_LINES
        ));
    }
    for note in notes {
        hint.push_str(&format!("Note: {note}.\n"));
    }
    hint
}

#[cfg(test)]
mod tests;
