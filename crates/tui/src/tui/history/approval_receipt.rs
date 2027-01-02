use ratatui::style::Style;
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use super::{ToolStatus, tool_glyph_color};
use crate::tui::color_compat::ascii_safe_enabled;
use crate::tui::widgets::tool_card::ToolFamily;
use codewhale_palette as palette;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalReceiptOutcome {
    AllowedOnce,
    AllowedInConversation,
    AlwaysAllowedInRepo,
    AlwaysAllowedOnAccount,
    Denied,
}

impl ApprovalReceiptOutcome {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::AllowedOnce => "Allowed once",
            Self::AllowedInConversation => "Allowed in this conversation",
            Self::AlwaysAllowedInRepo => "Always allowed in this repo",
            Self::AlwaysAllowedOnAccount => "Always allowed on your account",
            Self::Denied => "Denied",
        }
    }

    fn glyph(self, ascii: bool) -> &'static str {
        match (self, ascii) {
            (Self::Denied, true) => "x",
            (Self::Denied, false) => "✕",
            (_, true) => "v",
            (_, false) => "✓",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalReceiptCell {
    pub outcome: ApprovalReceiptOutcome,
    pub subject: String,
}

impl ApprovalReceiptCell {
    #[must_use]
    pub fn new(outcome: ApprovalReceiptOutcome, subject: impl Into<String>) -> Self {
        Self {
            outcome,
            subject: subject.into(),
        }
    }

    #[must_use]
    pub fn plain_summary(&self) -> String {
        let subject = codewhale_ratatui::visible_text(&self.subject, false);
        format!("{} · {subject}", self.outcome.label())
    }

    pub(crate) fn render(&self, width: u16) -> Vec<Line<'static>> {
        let ascii = ascii_safe_enabled();
        let mark = format!("{} ", self.outcome.glyph(ascii));
        let label = format!("{}  ", self.outcome.label());
        let budget = usize::from(width).saturating_sub(mark.width());
        let label = codewhale_localization::truncate_to_width(&label, budget);
        let visible_subject = codewhale_ratatui::visible_text(&self.subject, ascii);
        let subject = codewhale_localization::truncate_to_width(
            &visible_subject,
            budget.saturating_sub(label.width()),
        );
        let ink = if self.outcome == ApprovalReceiptOutcome::Denied {
            palette::STATUS_WARNING
        } else {
            tool_glyph_color(ToolStatus::Success, ToolFamily::Run)
        };
        vec![Line::from(vec![
            Span::styled(mark, Style::default().fg(ink)),
            Span::styled(label, Style::default().fg(palette::TEXT_SOFT)),
            Span::styled(subject, Style::default().fg(palette::TEXT_MUTED)),
        ])]
    }
}
