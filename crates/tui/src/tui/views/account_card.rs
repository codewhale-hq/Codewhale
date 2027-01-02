use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use codewhale_engine::mcp::account_connector::AccountCard;
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_palette as palette;
use codewhale_ratatui::visible_text;
use codewhale_tui_kit::menu_style;
use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Paragraph, Widget},
};
use serde_json::Value;
use unicode_width::UnicodeWidthStr;

use super::search_consent::wrap_text;
use crate::tui::approval::{ApprovalOwner, ENTER_ARMING_DELAY, ENTER_QUIET_GAP, ReviewDecision};
use crate::tui::views::{
    ActionHint, ModalKind, ModalView, SurfaceFrame, ViewAction, ViewEvent, action_footer_lines,
    active_modal_accent_color, render_modal_footer, render_rounded_modal,
};

const FEWEST_DETAIL_ROWS: usize = 3;
const MOST_DETAIL_ROWS: usize = 14;
const PAGE: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Choice {
    Deny,
    Always,
    Once,
}

pub struct AccountCardView {
    tool_id: String,
    tool_name: String,
    approval_key: String,
    card: AccountCard,
    details: Vec<String>,
    owner: Option<ApprovalOwner>,
    locale: Locale,
    timeout: Option<Duration>,
    requested_at: Instant,
    answerable_since: Option<Instant>,
    last_key_at: Option<Instant>,
    first_row: Cell<usize>,
    rows_below: Cell<usize>,
    hitboxes: RefCell<Vec<(Choice, Rect)>>,
}

type ChoiceRow = (Line<'static>, Vec<(Choice, u16, u16)>);

struct Body {
    before: Vec<(String, Style)>,
    details: Vec<String>,
    after: Vec<(String, Style)>,
}

impl AccountCardView {
    #[must_use]
    pub fn new(
        tool_id: &str,
        tool_name: &str,
        approval_key: &str,
        card: AccountCard,
        input: &Value,
        locale: Locale,
    ) -> Self {
        Self {
            tool_id: tool_id.to_owned(),
            tool_name: tool_name.to_owned(),
            approval_key: approval_key.to_owned(),
            card,
            details: AccountCard::details(input)
                .iter()
                .map(|line| visible_text(line, false))
                .collect(),
            owner: None,
            locale,
            timeout: None,
            requested_at: Instant::now(),
            answerable_since: None,
            last_key_at: None,
            first_row: Cell::new(0),
            rows_below: Cell::new(0),
            hitboxes: RefCell::new(Vec::new()),
        }
    }

    #[must_use]
    pub fn with_owner(mut self, owner: Option<ApprovalOwner>) -> Self {
        self.owner = owner;
        self
    }

    #[must_use]
    pub fn with_timeout(mut self, timeout: Option<Duration>) -> Self {
        self.timeout = timeout.filter(|timeout| !timeout.is_zero());
        self
    }

    fn text(&self, id: MessageId) -> String {
        tr(self.locale, id).replace("{connection}", &visible_text(&self.card.connection, false))
    }

    fn subject(&self) -> String {
        visible_text(
            &format!("{}: {}", self.card.connection, self.card.tool),
            false,
        )
    }

    fn body(&self, width: u16) -> Body {
        let strong = Style::default()
            .fg(palette::TEXT_PRIMARY)
            .add_modifier(Modifier::BOLD);
        let primary = Style::default().fg(palette::TEXT_PRIMARY);
        let muted = Style::default().fg(palette::TEXT_MUTED);
        let mut before = Vec::new();
        let add = |lines: &mut Vec<(String, Style)>, text: &str, style: Style| {
            lines.extend(wrap_text(text, width).into_iter().map(|line| (line, style)));
        };
        if let Some(owner) = &self.owner {
            add(&mut before, &owner.header(self.locale), muted);
        }
        add(&mut before, &self.subject(), strong);
        let effect = if self.card.read_only == Some(true) {
            MessageId::AccountConnectorCardReads
        } else {
            MessageId::AccountConnectorCardWrites
        };
        add(&mut before, &self.text(effect), primary);
        if let Some(reason) = &self.card.reason {
            add(&mut before, &visible_text(reason, false), primary);
        }
        before.push((String::new(), primary));
        let mut details: Vec<String> = self
            .details
            .iter()
            .flat_map(|line| match wrap_text(line, width) {
                lines if lines.is_empty() => vec![String::new()],
                lines => lines,
            })
            .collect();
        if details.is_empty() {
            details = wrap_text(&self.text(MessageId::AccountConnectorCardNothing), width);
        }
        let mut after = vec![(String::new(), primary)];
        if self.card.can_always_allow {
            add(
                &mut after,
                &self.text(MessageId::AccountConnectorCardAlwaysNote),
                muted,
            );
            after.push((String::new(), primary));
        }
        Body {
            before,
            details,
            after,
        }
    }

    fn choices(&self) -> Vec<(Choice, MessageId)> {
        let mut choices = vec![(Choice::Deny, MessageId::AccountConnectorCardDeny)];
        if self.card.can_always_allow {
            choices.push((Choice::Always, MessageId::AccountConnectorCardAlways));
        }
        choices.push((Choice::Once, MessageId::AccountConnectorCardOnce));
        choices
    }

    fn hints(&self) -> Vec<ActionHint> {
        let mut hints = vec![ActionHint::new(
            "Enter",
            self.text(MessageId::AccountConnectorCardOnce),
        )];
        if self.card.can_always_allow {
            hints.push(ActionHint::new(
                "a",
                self.text(MessageId::AccountConnectorCardAlways),
            ));
        }
        hints.push(ActionHint::new(
            "n",
            self.text(MessageId::AccountConnectorCardDeny),
        ));
        hints.push(ActionHint::new(
            "↑/↓",
            self.text(MessageId::PagerActionScroll),
        ));
        hints.push(ActionHint::new(
            "Esc",
            self.text(MessageId::ApprovalOptionAbortTurn),
        ));
        hints
    }

    fn scroll(&self, forward: bool, rows: usize) {
        let first = self.first_row.get();
        self.first_row.set(if forward {
            first + rows.min(self.rows_below.get())
        } else {
            first.saturating_sub(rows)
        });
    }

    fn decide(&self, decision: ReviewDecision, timed_out: bool) -> ViewAction {
        ViewAction::EmitAndClose(ViewEvent::ApprovalDecision {
            tool_id: self.tool_id.clone(),
            tool_name: self.tool_name.clone(),
            decision,
            timed_out,
            approval_key: self.approval_key.clone(),
            approval_grouping_key: self.approval_key.clone(),
            persistent_rules: Vec::new(),
            subject: Some(self.subject()),
        })
    }

    fn commit(&self, choice: Choice) -> ViewAction {
        let decision = match choice {
            Choice::Deny => ReviewDecision::Denied,
            Choice::Always => ReviewDecision::ApprovedForSession,
            Choice::Once => ReviewDecision::Approved,
        };
        self.decide(decision, false)
    }

    fn armed(&mut self, now: Instant, previous_key: Option<Instant>) -> bool {
        let since = *self.answerable_since.get_or_insert(now);
        now.saturating_duration_since(since) >= ENTER_ARMING_DELAY
            && previous_key.is_none_or(|at| now.saturating_duration_since(at) >= ENTER_QUIET_GAP)
    }

    fn content_width(width: u16) -> u16 {
        width.saturating_sub(4)
    }

    fn detail_rows(&self, body: &Body, area: Rect) -> usize {
        let width = Self::content_width(area.width);
        let footer = action_footer_lines(&self.hints(), width).len();
        let choices = self.choice_rows(width).len();
        let fixed = body.before.len() + body.after.len() + choices + footer + 2;
        let room = usize::from(area.height).saturating_sub(fixed + 1);
        body.details
            .len()
            .min(MOST_DETAIL_ROWS)
            .min(room.max(FEWEST_DETAIL_ROWS))
    }

    fn choice_rows(&self, width: u16) -> Vec<ChoiceRow> {
        const GAP: u16 = 2;
        let labels: Vec<(Choice, String, u16)> = self
            .choices()
            .into_iter()
            .map(|(choice, label)| {
                let label = format!(" {} ", self.text(label));
                let cells = u16::try_from(UnicodeWidthStr::width(label.as_str())).unwrap_or(0);
                (choice, label, cells)
            })
            .collect();
        let span = |labels: &[(Choice, String, u16)]| {
            let gaps = GAP * u16::try_from(labels.len().saturating_sub(1)).unwrap_or(0);
            labels.iter().map(|(_, _, cells)| cells).sum::<u16>() + gaps
        };
        if span(&labels) <= width {
            return vec![Self::choice_row(
                labels.as_slice(),
                width - span(&labels),
                GAP,
            )];
        }
        labels
            .chunks(1)
            .map(|label| Self::choice_row(label, width.saturating_sub(span(label)), GAP))
            .collect()
    }

    fn choice_row(labels: &[(Choice, String, u16)], start: u16, gap: u16) -> ChoiceRow {
        let mut at = start;
        let mut spans = vec![Span::raw(" ".repeat(usize::from(at)))];
        let mut boxes = Vec::new();
        for (index, (choice, label, cells)) in labels.iter().enumerate() {
            if index > 0 {
                spans.push(Span::raw(" ".repeat(usize::from(gap))));
                at += gap;
            }
            let style = if *choice == Choice::Once {
                menu_style::selected_row_style()
                    .fg(active_modal_accent_color())
                    .add_modifier(Modifier::REVERSED | Modifier::BOLD)
            } else {
                Style::default()
                    .fg(palette::TEXT_PRIMARY)
                    .add_modifier(Modifier::BOLD)
            };
            spans.push(Span::styled(label.clone(), style));
            boxes.push((*choice, at, *cells));
            at += cells;
        }
        (Line::from(spans), boxes)
    }
}

impl ModalView for AccountCardView {
    fn kind(&self) -> ModalKind {
        ModalKind::Approval
    }

    fn set_locale(&mut self, locale: Locale) {
        self.locale = locale;
    }

    fn approval_request_id(&self) -> Option<&str> {
        Some(&self.tool_id)
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn handle_key(&mut self, key: KeyEvent) -> ViewAction {
        if key.kind != KeyEventKind::Press
            || !key.modifiers.difference(KeyModifiers::SHIFT).is_empty()
        {
            return ViewAction::None;
        }
        let now = Instant::now();
        let previous_key = if matches!(key.code, KeyCode::Enter | KeyCode::Char(_)) {
            self.last_key_at.replace(now)
        } else {
            self.last_key_at
        };
        let answer = match key.code {
            KeyCode::Enter | KeyCode::Char('y' | 'Y') => Some(Choice::Once),
            KeyCode::Char('a' | 'A') if self.card.can_always_allow => Some(Choice::Always),
            KeyCode::Char('n' | 'N' | 'd' | 'D') => Some(Choice::Deny),
            _ => None,
        };
        if let Some(choice) = answer {
            if self.armed(now, previous_key) {
                return self.commit(choice);
            }
            if key.code == KeyCode::Enter {
                return ViewAction::Emit(ViewEvent::StatusToast {
                    message: self.text(MessageId::ApprovalEnterIgnored),
                    level: crate::tui::app::StatusToastLevel::Info,
                });
            }
            return ViewAction::None;
        }
        self.answerable_since.get_or_insert(now);
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.scroll(false, 1),
            KeyCode::Down | KeyCode::Char('j') => self.scroll(true, 1),
            KeyCode::PageUp => self.scroll(false, PAGE),
            KeyCode::PageDown => self.scroll(true, PAGE),
            KeyCode::Esc => return self.decide(ReviewDecision::Abort, false),
            _ => {}
        }
        ViewAction::None
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) -> ViewAction {
        match mouse.kind {
            MouseEventKind::ScrollUp => self.scroll(false, 1),
            MouseEventKind::ScrollDown => self.scroll(true, 1),
            MouseEventKind::Down(MouseButton::Left) => {
                let position = Position::new(mouse.column, mouse.row);
                let choice = self
                    .hitboxes
                    .borrow()
                    .iter()
                    .find_map(|(choice, rect)| rect.contains(position).then_some(*choice));
                let previous_key = self.last_key_at;
                if let Some(choice) = choice
                    && self.armed(Instant::now(), previous_key)
                {
                    return self.commit(choice);
                }
            }
            _ => {}
        }
        ViewAction::None
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        let card = self.occupied_region(area);
        if card.width < 8 || card.height < 3 {
            return;
        }
        let (inner, _) = render_rounded_modal(
            card,
            card,
            buf,
            SurfaceFrame::new(self.text(MessageId::AccountConnectorCardTitle)),
        );
        let content = render_modal_footer(inner, buf, &self.hints());
        let body = self.body(content.width);
        let rows = self.detail_rows(&body, area);
        let last_first = body.details.len().saturating_sub(rows);
        let first = self.first_row.get().min(last_first);
        self.first_row.set(first);
        self.rows_below.set(last_first - first);
        let primary = Style::default().fg(palette::TEXT_PRIMARY);
        let muted = Style::default().fg(palette::TEXT_MUTED);
        let styled = |(text, style): (String, Style)| Line::from(Span::styled(text, style));
        let mut lines: Vec<Line<'static>> = body.before.into_iter().map(styled).collect();
        lines.extend(
            body.details
                .into_iter()
                .skip(first)
                .take(rows)
                .map(|line| styled((line, primary))),
        );
        if last_first > 0 {
            let more = tr(self.locale, MessageId::ApprovalMoreLines)
                .replace("{count}", &(last_first - first).to_string());
            lines.push(styled((more, muted)));
        }
        lines.extend(body.after.into_iter().map(styled));
        let mut hitboxes = self.hitboxes.borrow_mut();
        hitboxes.clear();
        for (choices, boxes) in self.choice_rows(content.width) {
            let y = content
                .y
                .saturating_add(u16::try_from(lines.len()).unwrap_or(u16::MAX));
            lines.push(choices);
            if y < content.bottom() {
                hitboxes.extend(
                    boxes
                        .into_iter()
                        .map(|(choice, x, cells)| (choice, Rect::new(content.x + x, y, cells, 1))),
                );
            }
        }
        Paragraph::new(lines).render(content, buf);
    }

    fn occupied_region(&self, area: Rect) -> Rect {
        let width = Self::content_width(area.width);
        let body = self.body(width);
        let rows = self.detail_rows(&body, area);
        let scrolls = usize::from(body.details.len() > rows);
        let footer = action_footer_lines(&self.hints(), width).len();
        let choices = self.choice_rows(width).len();
        let height = body.before.len() + rows + scrolls + body.after.len() + choices + footer + 2;
        let height = u16::try_from(height).unwrap_or(u16::MAX).min(area.height);
        Rect::new(
            area.x,
            area.bottom().saturating_sub(height),
            area.width,
            height,
        )
    }

    fn docked_height(&self, _width: u16) -> u16 {
        1
    }

    fn on_became_top(&mut self, at: Instant) {
        self.answerable_since = Some(at);
    }

    fn tick(&mut self) -> ViewAction {
        self.answerable_since.get_or_insert_with(Instant::now);
        if self
            .timeout
            .is_some_and(|timeout| self.requested_at.elapsed() >= timeout)
        {
            return self.decide(ReviewDecision::Denied, true);
        }
        ViewAction::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn settled_at() -> Instant {
        Instant::now()
            .checked_sub(ENTER_ARMING_DELAY)
            .expect("monotonic clock past the arming delay")
    }

    fn card_view(can_always_allow: bool, input: &Value, locale: Locale) -> AccountCardView {
        let card = AccountCard::for_tests(can_always_allow);
        let mut view = AccountCardView::new(
            "call-1",
            "mcp_codewhale-account_mail__send",
            "account-connector:call-1",
            card.clone(),
            &card.on(input),
            locale,
        );
        view.on_became_top(settled_at());
        view
    }

    fn view(can_always_allow: bool) -> AccountCardView {
        let input = json!({"to": "pat@example.test", "body": "Hello"});
        card_view(can_always_allow, &input, Locale::En)
    }

    fn press(view: &mut AccountCardView, code: KeyCode) -> ViewAction {
        view.handle_key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn rendered(view: &AccountCardView, width: u16, height: u16) -> String {
        let area = Rect::new(0, 0, width, height);
        let mut buf = Buffer::empty(area);
        view.render(area, &mut buf);
        (0..height)
            .map(|y| {
                let mut row = String::new();
                let mut x = 0;
                while x < width {
                    let symbol = buf[(x, y)].symbol();
                    row.push_str(symbol);
                    x += u16::try_from(UnicodeWidthStr::width(symbol))
                        .unwrap_or(1)
                        .max(1);
                }
                row
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn decided(action: ViewAction) -> (ReviewDecision, String, Option<String>) {
        match action {
            ViewAction::EmitAndClose(ViewEvent::ApprovalDecision {
                decision,
                approval_key,
                subject,
                persistent_rules,
                timed_out: false,
                ..
            }) => {
                assert!(persistent_rules.is_empty());
                (decision, approval_key, subject)
            }
            other => panic!("expected an answer, got {other:?}"),
        }
    }

    #[test]
    fn the_card_names_the_connection_the_action_and_everything_that_is_sent() {
        let text = rendered(&view(true), 90, 24);
        for shown in [
            "Use this connector?",
            "Mail (work): Send an email",
            "Can make changes in Mail (work).",
            "to: pat@example.test",
            "body: Hello",
            "Always allow applies to your Codewhale account",
            "Don't allow",
            "Always allow",
            "Allow once",
        ] {
            assert!(text.contains(shown), "{shown}\n{text}");
        }
        assert!(!text.contains("codewhale_account_connector"), "{text}");
        let empty = card_view(true, &json!({}), Locale::En);
        assert!(rendered(&empty, 90, 24).contains("No details are sent with this action."));
    }

    #[test]
    fn a_recipient_that_reads_backwards_is_shown_as_it_is_sent() {
        let input = json!({"to": "pat\u{202e}tset.elpmaxe@eve"});
        let text = rendered(&card_view(true, &input, Locale::En), 90, 24);
        assert!(text.contains(r"to: pat\u202etset.elpmaxe@eve"), "{text}");
        assert!(!text.contains('\u{202e}'));
    }

    #[test]
    fn every_key_gives_the_answer_it_names() {
        for (code, decision) in [
            (KeyCode::Enter, ReviewDecision::Approved),
            (KeyCode::Char('y'), ReviewDecision::Approved),
            (KeyCode::Char('a'), ReviewDecision::ApprovedForSession),
            (KeyCode::Char('n'), ReviewDecision::Denied),
            (KeyCode::Char('d'), ReviewDecision::Denied),
            (KeyCode::Esc, ReviewDecision::Abort),
        ] {
            let mut view = view(true);
            let (given, key, subject) = decided(press(&mut view, code));
            assert_eq!(given, decision, "{code:?}");
            assert_eq!(key, "account-connector:call-1");
            assert_eq!(subject.as_deref(), Some("Mail (work): Send an email"));
        }
        let mut view = view(true);
        view.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL));
        assert!(matches!(
            view.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL)),
            ViewAction::None
        ));
    }

    #[test]
    fn always_allow_is_only_there_when_the_account_can_take_it() {
        let mut once = view(false);
        let text = rendered(&once, 90, 24);
        assert!(!text.contains("Always allow"), "{text}");
        assert!(matches!(
            press(&mut once, KeyCode::Char('a')),
            ViewAction::None
        ));
        assert_eq!(once.hitboxes.borrow().len(), 2);
    }

    #[test]
    fn keys_typed_before_the_card_was_readable_answer_nothing() {
        let mut view = view(true);
        view.on_became_top(Instant::now());
        for key in ['y', 'a', 'n'] {
            assert!(matches!(
                press(&mut view, KeyCode::Char(key)),
                ViewAction::None
            ));
        }
        assert!(matches!(
            press(&mut view, KeyCode::Enter),
            ViewAction::Emit(ViewEvent::StatusToast { .. })
        ));
    }

    #[test]
    fn a_long_message_scrolls_and_the_answers_stay_on_screen() {
        let input: serde_json::Map<String, Value> = (10..60)
            .map(|line| (format!("line_{line}"), json!("text")))
            .collect();
        let mut view = card_view(true, &Value::Object(input), Locale::En);
        let first = rendered(&view, 80, 24);
        assert!(first.contains("line_10: text") && !first.contains("line_59"));
        assert!(first.contains("Allow once"), "{first}");
        for _ in 0..20 {
            press(&mut view, KeyCode::PageDown);
            rendered(&view, 80, 24);
        }
        let last = rendered(&view, 80, 24);
        assert!(last.contains("line_59: text"), "{last}");
        assert!(last.contains("Allow once"), "{last}");
        press(&mut view, KeyCode::PageUp);
        assert!(!rendered(&view, 80, 24).contains("line_59"));
    }

    #[test]
    fn a_click_gives_the_answer_under_it() {
        for (choice, decision) in [
            (Choice::Once, ReviewDecision::Approved),
            (Choice::Always, ReviewDecision::ApprovedForSession),
            (Choice::Deny, ReviewDecision::Denied),
        ] {
            let mut view = view(true);
            rendered(&view, 90, 24);
            let rect = view
                .hitboxes
                .borrow()
                .iter()
                .find_map(|(at, rect)| (*at == choice).then_some(*rect))
                .unwrap();
            let click = view.handle_mouse(MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: rect.x + 1,
                row: rect.y,
                modifiers: KeyModifiers::NONE,
            });
            assert_eq!(decided(click).0, decision);
        }
    }

    #[test]
    fn every_language_keeps_all_three_answers_on_a_narrow_screen() {
        for locale in Locale::shipped() {
            for (width, height) in [(90, 24), (44, 24)] {
                let input = json!({"to": "pat@example.test"});
                let view = card_view(true, &input, *locale);
                let text = rendered(&view, width, height);
                let boxes = view.hitboxes.borrow();
                assert_eq!(boxes.len(), 3, "{locale:?} {width}\n{text}");
                assert!(
                    boxes.iter().all(|(_, rect)| rect.right() <= width),
                    "{locale:?} {width}\n{text}"
                );
                for id in [
                    MessageId::AccountConnectorCardOnce,
                    MessageId::AccountConnectorCardAlways,
                    MessageId::AccountConnectorCardDeny,
                ] {
                    assert!(
                        text.contains(tr(*locale, id).as_ref()),
                        "{locale:?} {width} {id:?}\n{text}"
                    );
                }
                assert!(
                    text.contains("pat@example.test"),
                    "{locale:?} {width}\n{text}"
                );
                assert!(!text.contains("{connection}"), "{locale:?}\n{text}");
            }
        }
    }

    #[test]
    fn an_unanswered_card_times_out_as_a_no() {
        let mut view = view(true).with_timeout(Some(Duration::from_millis(1)));
        std::thread::sleep(Duration::from_millis(5));
        assert!(matches!(
            view.tick(),
            ViewAction::EmitAndClose(ViewEvent::ApprovalDecision {
                decision: ReviewDecision::Denied,
                timed_out: true,
                ..
            })
        ));
    }
}
