use std::borrow::Cow;

use codewhale_localization::{Locale, MessageId, tr};

use super::{
    GenericToolCell, ToolCell, ToolStatus, is_request_user_input, tool_receipt_label,
    tool_status_label,
};
use crate::tui::widgets::tool_card::ToolFamily;

impl GenericToolCell {
    pub(super) fn waits_for_person(&self) -> bool {
        self.status == ToolStatus::Running && is_request_user_input(&self.name)
    }

    pub(super) fn header_status(&self) -> ToolStatus {
        if self.waits_for_person() {
            ToolStatus::Queued
        } else {
            self.status
        }
    }

    pub(super) fn receipt_label(&self, family: ToolFamily, locale: Locale) -> Cow<'static, str> {
        if self.waits_for_person() {
            tr(locale, MessageId::ToolStatusWaitingForYou)
        } else {
            tool_receipt_label(family, self.status, self.output.as_deref(), locale)
        }
    }
}

impl super::HistoryCell {
    pub(crate) fn waits_for_answer(&self) -> bool {
        matches!(self, Self::Tool(ToolCell::Generic(cell)) if cell.waits_for_person())
    }
}

pub(crate) fn question_asked(input: &serde_json::Value) -> Option<String> {
    let questions = input.get("questions")?.as_array()?;
    let first = questions.first()?.get("question")?.as_str()?.trim();
    if first.is_empty() {
        return None;
    }
    Some(match questions.len() - 1 {
        0 => first.to_owned(),
        more => format!("{first}  +{more}"),
    })
}

impl ToolCell {
    pub(crate) fn timeline_status(&self, locale: Locale) -> Option<Cow<'static, str>> {
        match self {
            ToolCell::Generic(cell) if cell.waits_for_person() => {
                Some(tr(locale, MessageId::ToolStatusWaitingForYou))
            }
            _ => self
                .status()
                .map(|status| tool_status_label(status, locale)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::app::App;
    use crate::tui::history::{HistoryCell, RenderMode};
    use crate::tui::tool_routing::{
        handle_tool_call_complete, handle_tool_call_started, handle_tool_execution_started,
    };
    use codewhale_engine::tools::spec::ToolResult;

    fn card(name: &str, status: ToolStatus) -> GenericToolCell {
        GenericToolCell {
            name: name.to_string(),
            status,
            input_summary: None,
            output: None,
            prompts: None,
            spillover_path: None,
            output_summary: None,
            is_diff: false,
        }
    }

    fn text(card: &GenericToolCell, mode: RenderMode, locale: Locale) -> String {
        card.lines_with_mode_and_locale(100, true, mode, locale)
            .iter()
            .flat_map(|line| line.spans.iter().map(|span| span.content.as_ref()))
            .collect()
    }

    #[test]
    fn an_open_question_waits_for_the_person_until_it_is_answered() {
        let mut app = App::new(
            crate::tui::test_support::test_tui_options(std::path::PathBuf::from(".")),
            &codewhale_runtime::config::Config::default(),
        );
        handle_tool_call_started(
            &mut app,
            "ask-1",
            "request_user_input",
            &serde_json::json!({"questions": [{"id": "pick", "question": "Which one?"}]}),
        );
        handle_tool_execution_started(&mut app, "ask-1");
        let index = app.tool_cells["ask-1"];
        let cell = app.cell_at_virtual_index(index).expect("question card");
        let HistoryCell::Tool(tool) = cell else {
            panic!("expected a tool card");
        };
        let ToolCell::Generic(open) = tool else {
            panic!("expected a question card");
        };
        assert_eq!(open.status, ToolStatus::Running);
        for mode in [RenderMode::Live, RenderMode::Transcript] {
            let shown = text(open, mode, Locale::En);
            assert!(shown.contains("waiting for you"), "{shown}");
            assert_eq!(shown.matches("Which one?").count(), 1, "{shown}");
            assert!(!shown.contains("running"), "{shown}");
        }
        assert_eq!(
            tool.timeline_status(Locale::En).as_deref(),
            Some("waiting for you")
        );
        assert!(!cell.has_live_motion());

        handle_tool_call_complete(
            &mut app,
            "ask-1",
            "request_user_input",
            &Ok(ToolResult::success("{}")),
        );
        assert!(
            app.history
                .iter()
                .chain(app.active_cell.iter().flat_map(|active| active.entries()))
                .all(|cell| !matches!(
                    cell,
                    HistoryCell::Tool(ToolCell::Generic(card)) if card.waits_for_person()
                ))
        );
    }

    #[test]
    fn only_an_open_question_says_waiting_for_you() {
        for status in [
            ToolStatus::Queued,
            ToolStatus::Success,
            ToolStatus::Failed,
            ToolStatus::Stopped,
        ] {
            let settled = card("request_user_input", status);
            assert!(!settled.waits_for_person(), "{status:?}");
            assert!(!text(&settled, RenderMode::Live, Locale::En).contains("waiting for you"));
        }
        let working = card("some_plugin_tool", ToolStatus::Running);
        let shown = text(&working, RenderMode::Live, Locale::En);
        assert!(shown.contains("running"), "{shown}");
        assert!(!shown.contains("waiting for you"), "{shown}");
    }

    #[test]
    fn an_open_question_has_the_waiting_rail_and_live_work_the_running_one() {
        use crate::tui::history::tool_rail_color;

        let waiting = tool_rail_color(ToolStatus::Queued);
        let running = tool_rail_color(ToolStatus::Running);
        assert_ne!(waiting, running);
        for (name, rail) in [
            ("request_user_input", waiting),
            ("some_plugin_tool", running),
        ] {
            let mut open = card(name, ToolStatus::Running);
            open.input_summary = Some("Which one?".to_string());
            for mode in [RenderMode::Live, RenderMode::Transcript] {
                let lines = open.lines_with_mode_and_locale(100, true, mode, Locale::En);
                assert!(!lines.is_empty(), "{name} {mode:?}");
                for line in &lines {
                    assert_eq!(line.spans[0].style.fg, Some(rail), "{name} {mode:?}");
                }
            }
        }
    }

    #[test]
    fn every_language_says_the_question_is_waiting() {
        for &locale in Locale::shipped() {
            let open = card("request_user_input", ToolStatus::Running);
            let shown = text(&open, RenderMode::Live, locale);
            let waiting = tr(locale, MessageId::ToolStatusWaitingForYou);
            let running = tr(locale, MessageId::ToolReceiptRunning);
            assert!(shown.contains(waiting.as_ref()), "{locale:?}: {shown}");
            assert!(!shown.contains(running.as_ref()), "{locale:?}: {shown}");
        }
    }
}
