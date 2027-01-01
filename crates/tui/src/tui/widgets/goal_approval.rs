use codewhale_palette as palette;
use codewhale_tui_kit::ui_text::truncate_line_to_width;
use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
};
use unicode_width::UnicodeWidthStr;

use super::{ApprovalWidget, ascii_safe_enabled, wrap_text};

const COLLAPSED_ROWS: usize = 10;

pub(super) struct GoalPanel {
    pub(super) lines: Vec<Line<'static>>,
    pub(super) readable: bool,
}

impl ApprovalWidget<'_> {
    pub(super) fn goal_panel(&self, area: Rect) -> GoalPanel {
        let locale = self.view.locale();
        let ascii = ascii_safe_enabled();
        let edge = self.drawer_edge_glyph(ascii);
        let (_, edge_color, _) = self.edge_style();
        let width = usize::from(area.width).saturating_sub(edge.width());
        let available = usize::from(area.height.saturating_sub(1));
        let limit = if self.view.details_expanded {
            available
        } else {
            available.min(COLLAPSED_ROWS)
        };
        if width == 0 || limit == 0 {
            return GoalPanel {
                lines: Vec::new(),
                readable: false,
            };
        }

        let heading = wrap_text(&self.request.goal_heading(locale), width);
        let objective: Vec<String> = self
            .request
            .goal_objective(ascii)
            .iter()
            .flat_map(|line| wrap_text(line, width))
            .take(limit + 1)
            .collect();
        let room = limit.saturating_sub(heading.len());
        let (shown, tail) = if objective.len() <= room {
            let note = wrap_text(&self.request.goal_note(locale), width);
            let note = if objective.len() + note.len() <= room {
                note
            } else {
                Vec::new()
            };
            let mut tail = note;
            if self.request.owner.is_none() && objective.len() + tail.len() < room {
                let hint = codewhale_localization::tr(
                    locale,
                    codewhale_localization::MessageId::ApprovalGoalSettings,
                );
                tail.push(truncate_line_to_width(&hint, width));
            }
            (objective.len(), tail)
        } else {
            let hint = super::approval_truncation_hint(locale);
            let hint = hint.trim();
            let wrapped = wrap_text(hint, width);
            let hint = if wrapped.len() < room {
                wrapped
            } else {
                vec![truncate_line_to_width(hint, width)]
            };
            (room.saturating_sub(hint.len()), hint)
        };

        let heading_style = Style::default()
            .fg(palette::WHALE_ACTION)
            .add_modifier(Modifier::BOLD);
        let readable = shown > 0;
        let rows = heading
            .into_iter()
            .map(|row| (row, heading_style))
            .chain(
                objective
                    .into_iter()
                    .take(shown)
                    .map(|row| (row, Style::default().fg(palette::TEXT_PRIMARY))),
            )
            .chain(
                tail.into_iter()
                    .map(|row| (row, Style::default().fg(palette::TEXT_HINT))),
            )
            .take(limit);
        let edge_style = Style::default().fg(edge_color).add_modifier(Modifier::BOLD);
        GoalPanel {
            lines: rows
                .map(|(row, style)| {
                    Line::from(vec![
                        Span::styled(edge, edge_style),
                        Span::styled(row, style),
                    ])
                })
                .collect(),
            readable,
        }
    }
}

#[cfg(test)]
mod tests {
    use codewhale_localization::{Locale, MessageId, tr};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::buffer::Buffer;
    use serde_json::{Value, json};

    use super::*;
    use crate::tui::approval::{ApprovalRequest, ApprovalView, ReviewDecision};
    use crate::tui::views::{ModalView, ViewAction, ViewEvent};

    fn view(params: &Value, locale: Locale) -> ApprovalView {
        ApprovalView::new_for_locale(
            ApprovalRequest::new("goal", "create_goal", "", params, "goal"),
            locale,
        )
    }

    fn screen(view: &ApprovalView, width: u16, height: u16) -> String {
        let area = Rect::new(0, 0, width, height);
        let mut buf = Buffer::empty(area);
        view.render(area, &mut buf);
        (0..height)
            .map(|y| {
                let row: String = (0..width).map(|x| buf[(x, y)].symbol()).collect();
                format!("{}\n", row.trim_end())
            })
            .collect()
    }

    fn joined(screen: &str) -> String {
        screen
            .lines()
            .map(|line| line.trim_start_matches(['┃', '|']))
            .collect::<String>()
            .split_whitespace()
            .collect()
    }

    fn press(view: &mut ApprovalView, code: KeyCode) -> ViewAction {
        view.handle_key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn approved(action: &ViewAction) -> bool {
        matches!(
            action,
            ViewAction::EmitAndClose(ViewEvent::ApprovalDecision {
                decision: ReviewDecision::Approved,
                ..
            })
        )
    }

    #[test]
    fn objective_and_budget_are_on_screen_before_any_key() {
        let objective =
            "Move every parser test to the new fixture loader and keep the old names working";
        for (width, height) in [(40, 12), (80, 24), (140, 40)] {
            for locale in [Locale::En, Locale::De, Locale::ZhHans] {
                for budget in [Some(50_000), None] {
                    let mut params = json!({"objective": objective});
                    if let Some(tokens) = budget {
                        params["token_budget"] = json!(tokens);
                    }
                    let mut view = view(&params, locale);
                    let painted = joined(&screen(&view, width, height));
                    let budget_words = match budget {
                        Some(tokens) => tr(locale, MessageId::ApprovalGoalStart)
                            .replace("{tokens}", &tokens.to_string()),
                        None => tr(locale, MessageId::ApprovalGoalStartNoBudget).into_owned(),
                    };
                    for words in [objective, budget_words.as_str()] {
                        assert!(
                            painted.contains(&joined(words)),
                            "{words} at {width}x{height} {locale:?}: {painted}"
                        );
                    }
                    assert!(approved(&press(&mut view, KeyCode::Char('y'))));
                }
            }
        }
    }

    #[test]
    fn a_long_objective_says_it_is_cut_and_details_shows_the_rest() {
        let objective = (0..400)
            .map(|step| format!("step{step}"))
            .collect::<Vec<_>>()
            .join(" ");
        for width in [40, 80] {
            let mut view = view(&json!({"objective": objective}), Locale::En);
            let collapsed = screen(&view, width, 24);
            assert!(collapsed.contains("step0"), "{collapsed}");
            assert!(collapsed.contains("truncated"), "{collapsed}");
            press(&mut view, KeyCode::Char('d'));
            let expanded = screen(&view, width, 24);
            assert!(expanded.contains("truncated"), "{expanded}");
            assert!(expanded.matches("step").count() > collapsed.matches("step").count());
            let pager = view.handle_key(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::ALT));
            assert!(matches!(
                pager,
                ViewAction::Emit(ViewEvent::OpenTextPager { ref content, .. })
                    if content.contains("step399") && content.contains("no token budget")
            ));
        }
    }

    #[test]
    fn control_and_direction_characters_are_named_instead_of_drawn() {
        let params = json!({"objective": "Fix\u{1b}[2J the \u{202e}build\n\n\n\nthen stop"});
        let mut view = view(&params, Locale::En);
        let painted = screen(&view, 80, 24);
        assert!(!painted.contains(['\u{1b}', '\u{202e}']), "{painted:?}");
        for shown in ["ESC", "RLO", "build", "then stop"] {
            assert!(painted.contains(shown), "{shown}: {painted}");
        }
        let request = view.pending_approval_request().unwrap();
        assert!(!request.receipt_subject().contains('\u{202e}'));
        let pager = view.handle_key(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::ALT));
        assert!(matches!(
            pager,
            ViewAction::Emit(ViewEvent::OpenTextPager { ref content, .. })
                if !content.contains('\u{202e}') && content.contains("the \\u202ebuild")
        ));
    }

    #[test]
    fn a_goal_without_readable_text_can_only_be_denied() {
        for params in [Value::Null, json!({}), json!({"objective": " \n"})] {
            let mut view = view(&params, Locale::En);
            let painted = joined(&screen(&view, 80, 24));
            assert!(
                painted.contains(&joined("The goal text could not be read")),
                "{painted}"
            );
            assert_eq!(
                painted.contains(&joined("no token budget")),
                params.is_object()
            );
            view.handle_key(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::ALT));
            assert!(matches!(
                press(&mut view, KeyCode::Char('y')),
                ViewAction::Emit(ViewEvent::StatusToast { ref message, .. })
                    if message.contains("could not be read")
            ));
            assert!(matches!(
                press(&mut view, KeyCode::Char('n')),
                ViewAction::EmitAndClose(ViewEvent::ApprovalDecision {
                    decision: ReviewDecision::Denied,
                    ..
                })
            ));
        }
    }

    #[test]
    fn a_goal_that_was_never_readable_cannot_be_allowed_but_can_be_denied() {
        let params = json!({"objective": "Ship the parser", "token_budget": 10});
        for code in [KeyCode::Char('y'), KeyCode::Char('1'), KeyCode::Enter] {
            let mut view = view(&params, Locale::En);
            assert!(!approved(&press(&mut view, code)));
            screen(&view, 40, 1);
            assert!(matches!(
                press(&mut view, code),
                ViewAction::Emit(ViewEvent::StatusToast { .. })
            ));
            screen(&view, 40, 3);
            assert!(approved(&press(&mut view, code)));
        }
        let mut view = view(&params, Locale::En);
        assert!(matches!(
            press(&mut view, KeyCode::Char('n')),
            ViewAction::EmitAndClose(ViewEvent::ApprovalDecision {
                decision: ReviewDecision::Denied,
                ..
            })
        ));
    }

    #[test]
    fn goal_settings_shortcut_leaves_the_current_approval_pending() {
        let mut view = view(&json!({"objective": "Ship the parser"}), Locale::En);
        let painted = screen(&view, 80, 24);
        assert!(painted.contains("Future goal approvals"), "{painted}");
        assert!(matches!(
            press(&mut view, KeyCode::Char('g')),
            ViewAction::Emit(ViewEvent::OpenGoalSettings)
        ));
        assert!(matches!(
            press(&mut view, KeyCode::Char('n')),
            ViewAction::EmitAndClose(ViewEvent::ApprovalDecision {
                decision: ReviewDecision::Denied,
                ..
            })
        ));
    }

    #[test]
    fn a_goal_offers_no_standing_grant() {
        let mut view = view(&json!({"objective": "Ship the parser"}), Locale::En);
        screen(&view, 80, 24);
        for code in ['m', 'a', '2', 'p', 's'] {
            assert!(matches!(
                press(&mut view, KeyCode::Char(code)),
                ViewAction::None
            ));
        }
        assert!(!view.scopes_open);
        assert!(approved(&press(&mut view, KeyCode::Enter)));
    }
}
