use std::time::{Duration, Instant};

use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Checkpoints {
    pub excerpts: [Option<(usize, usize)>; 2],
    pub tail: usize,
    pub emphasis: u8,
}

#[derive(Default, Debug)]
pub(crate) struct ThinkingReadWindow {
    since: Option<Instant>,
    rows: usize,
    column: usize,
    unread_rows: usize,
    fast: bool,
    line_start: usize,
    processed: usize,
    paragraph: Option<(usize, usize)>,
    completed: bool,
    fence: Option<(u8, usize)>,
    checkpoints: Checkpoints,
    settling_since: Option<Instant>,
}

impl ThinkingReadWindow {
    pub fn skip_to(&mut self, offset: usize) {
        *self = Self {
            line_start: offset,
            processed: offset,
            ..Self::default()
        };
    }

    pub fn projection(&self) -> Checkpoints {
        if self.fast {
            self.checkpoints
        } else {
            Checkpoints::default()
        }
    }

    pub fn start_settling(&mut self, now: Instant) {
        self.checkpoints.emphasis = 2;
        self.settling_since = Some(now);
    }

    pub fn is_settling(&self) -> bool {
        self.settling_since.is_some()
    }

    pub fn advance_settling(&mut self, now: Instant) -> bool {
        let Some(since) = self.settling_since else {
            return false;
        };
        let elapsed = now.saturating_duration_since(since).as_millis();
        let next = match elapsed {
            0..100 => 2,
            100..200 => 1,
            _ => 0,
        };
        if next == 0 {
            self.settling_since = None;
        }
        let previous = std::mem::replace(&mut self.checkpoints.emphasis, next);
        previous != next
    }

    pub fn append(
        &mut self,
        source: &str,
        start: usize,
        now: Instant,
        width: usize,
        height: usize,
        following: bool,
    ) {
        if start != self.processed {
            self.skip_to(start);
        }
        self.processed = source.len();
        let added = &source[start..];
        if !self.fast {
            if self
                .since
                .is_none_or(|since| now.saturating_duration_since(since) >= Duration::from_secs(2))
            {
                self.since = Some(now);
                self.rows = 0;
            }
            let width = width.max(1);
            for piece in added.split_inclusive('\n') {
                let line = piece.trim_end_matches('\n');
                self.column += UnicodeWidthStr::width(line);
                let wrapped = self.column.saturating_sub(1) / width;
                self.column -= wrapped * width;
                let ended = piece.ends_with('\n');
                let rows = wrapped + usize::from(ended);
                self.rows += rows;
                if following {
                    self.unread_rows = 0;
                } else {
                    self.unread_rows += rows;
                }
                if ended {
                    self.column = 0;
                }
            }
            self.fast = self.rows >= 2 * height.max(3) || self.unread_rows >= height.max(3);
        }

        for (offset, _) in added.match_indices('\n') {
            let end = start + offset;
            let line_start = self.line_start;
            self.line_start = end + 1;
            let line = &source[line_start..end];
            let trimmed = line.trim();
            if trimmed.is_empty() {
                if self.fence.is_none() {
                    self.completed = true;
                }
                continue;
            }
            let fence = trimmed.as_bytes()[0];
            let run = trimmed.bytes().take_while(|&c| c == fence).count();
            if let Some((marker, size)) = self.fence {
                if fence == marker && run >= size && trimmed[run..].trim().is_empty() {
                    self.fence = None;
                }
                continue;
            }
            let heading = trimmed.trim_start_matches('#');
            let is_heading = heading.len() != trimmed.len() && heading.starts_with(' ');
            if self.completed || is_heading {
                self.settle(line_start);
            }
            if matches!(fence, b'`' | b'~') && run >= 3 {
                self.fence = Some((fence, run));
                continue;
            }
            if self.paragraph.is_none() && !line.starts_with("    ") && !trimmed.starts_with('|') {
                let title = if is_heading { heading.trim() } else { trimmed };
                let title = title
                    .strip_prefix("**")
                    .and_then(|s| s.strip_suffix("**"))
                    .unwrap_or(title);
                let excerpt = first_sentence(title);
                if excerpt.chars().any(char::is_alphanumeric) {
                    let from =
                        line_start + line.find(excerpt).expect("excerpt comes from this line");
                    self.paragraph = Some((from, from + excerpt.len()));
                }
            }
        }
        if self.completed && !source[self.line_start..].trim().is_empty() {
            self.settle(self.line_start);
        }
    }

    fn settle(&mut self, tail: usize) {
        if let Some(excerpt) = self.paragraph.take() {
            self.checkpoints.excerpts.rotate_left(1);
            self.checkpoints.excerpts[1] = Some(excerpt);
        }
        self.completed = false;
        self.checkpoints.tail = tail;
    }
}

fn first_sentence(line: &str) -> &str {
    for (idx, ch) in line.char_indices() {
        let end = idx + ch.len_utf8();
        if matches!(ch, '。' | '！' | '？')
            || (matches!(ch, '.' | '!' | '?') && line[end..].starts_with(char::is_whitespace))
        {
            return &line[..end];
        }
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fast_window_folds_completed_passages_at_the_next_live_passage() {
        let now = Instant::now();
        let mut window = ThinkingReadWindow::default();
        let mut text = String::new();
        let mut append = |piece: &str, when, window: &mut ThinkingReadWindow| {
            let start = text.len();
            text.push_str(piece);
            window.append(&text, start, when, 40, 8, true);
        };
        append("Inspect the config. Keep defaults.\n\n", now, &mut window);
        assert_eq!(window.projection(), Checkpoints::default());
        let middle = format!(
            "Found the stale path. Use the workspace root.\n{}\n\n",
            "tracked line\n".repeat(20)
        );
        append(&middle, now + Duration::from_millis(80), &mut window);
        append(
            "Checking the fallback",
            now + Duration::from_millis(96),
            &mut window,
        );
        let projection = window.projection();
        assert_eq!(
            projection
                .excerpts
                .map(|range| range.map(|(a, b)| &text[a..b])),
            [Some("Inspect the config."), Some("Found the stale path.")]
        );
        assert_eq!(&text[projection.tail..], "Checking the fallback");
    }

    #[test]
    fn slow_passages_stay_direct_and_unread_output_accumulates() {
        let now = Instant::now();
        for following in [true, false] {
            let mut window = ThinkingReadWindow::default();
            let mut text = String::new();
            for i in 0..12 {
                let start = text.len();
                text.push_str(&format!("Reading src/path.rs. Step {i}.\n\n"));
                window.append(
                    &text,
                    start,
                    now + Duration::from_secs(i * 3),
                    80,
                    8,
                    following,
                );
            }
            assert_eq!(window.projection().excerpts[1].is_some(), !following);
        }
    }

    #[test]
    fn emphasis_settles_in_two_beats_and_stops() {
        let now = Instant::now();
        let mut window = ThinkingReadWindow::default();
        window.start_settling(now);
        assert!(window.is_settling());
        assert!(!window.advance_settling(now + Duration::from_millis(80)));
        assert!(window.advance_settling(now + Duration::from_millis(110)));
        assert_eq!(window.checkpoints.emphasis, 1);
        assert!(window.advance_settling(now + Duration::from_millis(215)));
        assert_eq!(window.checkpoints.emphasis, 0);
        assert!(!window.is_settling());
    }

    #[test]
    fn fenced_examples_never_become_headlines_across_chunk_boundaries() {
        let text = format!(
            "## Résultat\n\n{}\n\nComparing paths.\n\nNext",
            "```\n\n# bogus\n\n```\n".repeat(10)
        );
        let mut window = ThinkingReadWindow::default();
        let now = Instant::now();
        for (start, ch) in text.char_indices() {
            window.append(&text[..start + ch.len_utf8()], start, now, 40, 8, true);
        }
        let projection = window.projection();
        assert_eq!(
            projection
                .excerpts
                .map(|range| range.map(|(a, b)| &text[a..b])),
            [Some("Résultat"), Some("Comparing paths.")]
        );
        assert_eq!(&text[projection.tail..], "Next");
    }
}
