use super::{ContentBlock, Message, Role};

#[derive(Default)]
pub(super) struct ContinuedText {
    prior: String,
    matched: usize,
    first: Option<usize>,
    repeated: bool,
}

impl ContinuedText {
    pub(super) fn new(history: &[std::sync::Arc<Message>], attempts: u32) -> Self {
        let interrupted = history
            .iter()
            .rev()
            .take(attempts as usize)
            .take_while(|message| message.role == Role::InterruptedAssistant)
            .count();
        let mut prior = String::new();
        for message in &history[history.len() - interrupted..] {
            let start = prior.len();
            for block in &message.content {
                match block {
                    ContentBlock::Thinking { .. } if prior.len() == start => {}
                    ContentBlock::Text { text, .. } => prior.push_str(text),
                    _ => return Self::default(),
                }
            }
            if prior.len() == start {
                return Self::default();
            }
        }
        Self {
            prior,
            ..Self::default()
        }
    }

    pub(super) fn visible(&mut self, index: usize, mut text: String) -> Option<String> {
        if self.prior.is_empty() || self.repeated {
            return Some(text);
        }
        let rest = &self.prior[self.matched..];
        if *self.first.get_or_insert(index) == index {
            if text.starts_with(rest) {
                text.drain(..rest.len());
                self.repeated = true;
                self.matched = 0;
                return (!text.is_empty()).then_some(text);
            }
            if rest.starts_with(text.as_str()) {
                self.matched += text.len();
                return None;
            }
        }
        text.insert_str(0, &self.prior[..self.matched]);
        self.matched = 0;
        self.prior.clear();
        Some(text)
    }

    pub(super) fn finish_block(&mut self) -> Option<(usize, String)> {
        if self.repeated {
            return None;
        }
        let index = self.first.take()?;
        let pending = self.prior[..self.matched].to_owned();
        self.prior.clear();
        self.matched = 0;
        (!pending.is_empty()).then_some((index, pending))
    }

    pub(super) fn suffix<'a>(&self, text: &'a str) -> &'a str {
        if self.repeated {
            text.strip_prefix(&self.prior).unwrap_or(text)
        } else {
            text
        }
    }

    pub(super) fn remove_from_answer(&self, text: &mut String) -> bool {
        if !self.repeated || !text.starts_with(&self.prior) {
            return false;
        }
        text.drain(..self.prior.len());
        text.trim().is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interrupted(parts: &[&str]) -> ContinuedText {
        let history = parts
            .iter()
            .map(|text| Message::interrupted_assistant(text).into())
            .collect::<Vec<_>>();
        ContinuedText::new(&history, parts.len() as u32)
    }

    #[test]
    fn continued_text_matches_split_unicode_and_multiple_interruptions() {
        let mut content = interrupted(&["深海", "🪼 "]);
        assert_eq!(content.visible(1, "深".into()), None);
        assert_eq!(content.visible(1, "海🪼 ".into()), None);
        assert_eq!(content.visible(1, "next".into()).as_deref(), Some("next"));
        assert_eq!(content.finish_block(), None);
        let mut answer = "深海🪼 next".to_owned();
        assert!(!content.remove_from_answer(&mut answer));
        assert_eq!(answer, "next");
        assert_eq!(content.suffix("深海🪼 "), "");
        assert_eq!(content.suffix("other"), "other");
        assert!(content.remove_from_answer(&mut "深海🪼 ".to_owned()));
    }

    #[test]
    fn continued_text_releases_short_or_divergent_prefix_once() {
        let mut content = interrupted(&["first"]);
        assert_eq!(content.visible(2, "fir".into()), None);
        assert_eq!(content.visible(2, "e".into()).as_deref(), Some("fire"));
        assert_eq!(content.finish_block(), None);
        let mut content = interrupted(&["first"]);
        assert_eq!(content.visible(3, "fir".into()), None);
        assert_eq!(content.finish_block(), Some((3, "fir".into())));
        assert_eq!(content.finish_block(), None);
        assert_eq!(content.visible(4, "first".into()).as_deref(), Some("first"));
    }

    #[test]
    fn continued_text_matches_only_visible_text_after_leading_reasoning() {
        let mut first = Message::interrupted_assistant("deep");
        first.content.insert(0, ContentBlock::thinking("first"));
        let mut second = Message::interrupted_assistant(" sea");
        second.content.insert(0, ContentBlock::thinking("second"));
        let history = [first.into(), second.into()];
        let mut content = ContinuedText::new(&history, 2);
        assert_eq!(content.visible(1, "deep ".into()), None);
        assert_eq!(
            content.visible(1, "sea life".into()).as_deref(),
            Some(" life")
        );
        assert_eq!(content.suffix("deep sea life"), " life");
        let mut divergent = ContinuedText::new(&history, 2);
        assert_eq!(
            divergent.visible(1, "deep end".into()).as_deref(),
            Some("deep end")
        );
    }

    #[test]
    fn continued_text_stays_out_of_mixed_content_and_fresh_requests() {
        let mut prior = Message::interrupted_assistant("text");
        prior.content.push(ContentBlock::thinking("state"));
        for (message, attempts) in [(prior, 1), (Message::interrupted_assistant("text"), 0)] {
            let mut content = ContinuedText::new(&[message.into()], attempts);
            assert_eq!(content.visible(0, "text".into()).as_deref(), Some("text"));
            assert_eq!(content.suffix("text"), "text");
        }
    }
}
