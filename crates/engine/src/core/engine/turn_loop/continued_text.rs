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
            for block in &message.content {
                if let ContentBlock::Text { text, .. } = block {
                    prior.push_str(text);
                } else {
                    return Self::default();
                }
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
