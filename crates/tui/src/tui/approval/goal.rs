use std::borrow::Cow;

use codewhale_engine::tools::approval_summary::goal_heading;
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_ratatui::visible_text;

use super::ApprovalRequest;

pub(super) fn is_goal(tool_name: &str) -> bool {
    tool_name == "create_goal"
}

impl ApprovalRequest {
    pub(crate) fn is_goal(&self) -> bool {
        is_goal(&self.tool_name)
    }

    pub(crate) fn goal_heading(&self, locale: Locale) -> String {
        goal_heading(locale, &self.params)
    }

    pub(crate) fn goal_objective(&self, ascii: bool) -> Vec<String> {
        self.params
            .get("objective")
            .and_then(|objective| objective.as_str())
            .unwrap_or_default()
            .lines()
            .map(|line| line.replace('\t', "    "))
            .filter(|line| !line.trim().is_empty())
            .map(|line| {
                let body = line.trim_matches(' ');
                let indent = line.len() - line.trim_start_matches(' ').len();
                format!("{}{}", " ".repeat(indent.min(8)), visible_text(body, ascii))
            })
            .collect()
    }

    pub(crate) fn goal_is_readable(&self) -> bool {
        !self.goal_objective(false).is_empty()
    }

    pub(crate) fn goal_note(&self, locale: Locale) -> Cow<'static, str> {
        tr(
            locale,
            if self.goal_is_readable() {
                MessageId::ApprovalGoalNote
            } else {
                MessageId::ApprovalGoalUnreadable
            },
        )
    }

    pub(super) fn goal_description(&self, locale: Locale) -> String {
        format!(
            "{}\n{}\n\n{}\n",
            self.goal_heading(locale),
            self.goal_note(locale),
            self.goal_objective(false).join("\n"),
        )
    }
}
