pub mod picker;

use std::cell::RefCell;
use std::time::{Duration, Instant};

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
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::tui::approval::{ENTER_ARMING_DELAY, ENTER_QUIET_GAP, ReviewDecision};
use crate::tui::views::{
    ActionHint, ModalKind, ModalView, SurfaceFrame, ViewAction, ViewEvent, action_footer_lines,
    active_modal_accent_color, render_modal_footer, render_rounded_modal,
};
use codewhale_engine::tools::web::consent::{
    CONSENT_MARKER_KEY, CONSENT_MARKER_VERSION, is_consent_approval_key,
};
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_palette as palette;
use codewhale_runtime::config::{SEARCH_PROVIDER_ANY, SearchProviderOption};
use codewhale_tui_kit::menu_style;

const MAX_VISIBLE_PROVIDERS: usize = 6;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchConsentRequest {
    pub tool_id: String,
    pub tool_name: String,
    pub approval_key: String,
    pub providers: Vec<SearchProviderOption>,
    pub selected: usize,
    pub image_provider: Option<String>,
    images_only: bool,
}

impl SearchConsentRequest {
    #[must_use]
    pub fn from_approval(
        tool_id: &str,
        tool_name: &str,
        approval_key: &str,
        input: &Value,
    ) -> Option<Self> {
        if !is_consent_approval_key(approval_key) {
            return None;
        }
        let marker = input.get(CONSENT_MARKER_KEY)?;
        let version = marker.get("version").and_then(Value::as_u64)?;
        if version == 0 || version > CONSENT_MARKER_VERSION {
            return None;
        }
        let providers: Vec<SearchProviderOption> =
            serde_json::from_value(marker.get("providers")?.clone()).ok()?;
        if providers.is_empty() {
            return None;
        }
        let selected_id = marker
            .get("selected")
            .and_then(Value::as_str)
            .unwrap_or(SEARCH_PROVIDER_ANY);
        let selected = providers
            .iter()
            .position(|option| option.id == selected_id)
            .unwrap_or(0);
        Some(Self {
            tool_id: tool_id.to_string(),
            tool_name: tool_name.to_string(),
            approval_key: approval_key.to_string(),
            images_only: marker
                .get("images_only")
                .and_then(Value::as_bool)
                .unwrap_or_else(|| {
                    input
                        .get("search_query")
                        .and_then(Value::as_array)
                        .is_none_or(Vec::is_empty)
                        && providers.len() == 1
                        && providers[0].id == SEARCH_PROVIDER_ANY
                }),
            providers,
            selected,
            image_provider: marker
                .get("image_provider")
                .and_then(Value::as_str)
                .filter(|id| matches!(*id, "duckduckgo_images" | "deepseek_search"))
                .map(str::to_owned),
        })
    }

    #[must_use]
    pub fn chosen_provider(&self) -> Option<&str> {
        self.providers
            .get(self.selected)
            .map(|option| option.id.as_str())
            .filter(|id| *id != SEARCH_PROVIDER_ANY)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Choice {
    Change,
    Deny,
    Enable,
}

pub struct SearchConsentView {
    picker: Option<picker::SearchPicker>,
    changing: bool,
    automatic: Option<String>,
    request: SearchConsentRequest,
    locale: Locale,
    timeout: Option<Duration>,
    requested_at: Instant,
    answerable_since: Option<Instant>,
    last_key_at: Option<Instant>,
    provider_hitboxes: RefCell<Vec<(usize, Rect)>>,
    choice_hitboxes: RefCell<Vec<(Choice, Rect)>>,
}

impl SearchConsentView {
    #[must_use]
    pub fn new(request: SearchConsentRequest, locale: Locale) -> Self {
        Self {
            picker: None,
            changing: false,
            automatic: None,
            request,
            locale,
            timeout: None,
            requested_at: Instant::now(),
            answerable_since: None,
            last_key_at: None,
            provider_hitboxes: RefCell::new(Vec::new()),
            choice_hitboxes: RefCell::new(Vec::new()),
        }
    }

    #[must_use]
    pub fn with_timeout(mut self, timeout: Option<Duration>) -> Self {
        self.timeout = timeout;
        self
    }

    #[must_use]
    pub fn with_search_config(mut self, config: &codewhale_runtime::config::Config) -> Self {
        if !self.image_only() {
            self.automatic = Some(
                self.request
                    .providers
                    .iter()
                    .find(|row| row.id == SEARCH_PROVIDER_ANY && row.label != "Any")
                    .map(|row| row.label.clone())
                    .unwrap_or_else(|| {
                        config
                            .clone()
                            .select_search_provider(None)
                            .display_name()
                            .to_owned()
                    }),
            );
            if self.request.providers.len() > 1 && !config.saved_search_provider_is_outranked() {
                self.picker = Some(picker::SearchPicker::new(
                    config,
                    self.locale,
                    "",
                    Some(&self.request),
                ));
            } else {
                let current = config.search_provider().as_str();
                self.request
                    .providers
                    .retain(|row| row.id == current || row.id == SEARCH_PROVIDER_ANY);
                self.request.selected = 0;
            }
        }
        self
    }

    fn image_only(&self) -> bool {
        self.request.image_provider.is_some() && self.request.images_only
    }

    fn image_label(&self) -> String {
        if self.request.image_provider.as_deref() == Some("deepseek_search") {
            tr(self.locale, MessageId::ImageConsentPaid).into_owned()
        } else {
            "DuckDuckGo Images".to_owned()
        }
    }

    fn deny_label(&self) -> MessageId {
        if self.image_only() {
            MessageId::ImageConsentSkip
        } else {
            MessageId::SearchConsentDeny
        }
    }

    fn body(&self) -> String {
        if self.image_only() {
            return tr(self.locale, MessageId::ImageConsentScope).into_owned();
        }
        let mut body = tr(self.locale, MessageId::SearchConsentBody).into_owned();
        if self.request.image_provider.is_some() {
            body.push_str(" · ");
            body.push_str(&self.image_label());
        }
        body.push(' ');
        body.push_str(&tr(self.locale, MessageId::SearchConsentScope));
        body
    }

    fn picker_action(&mut self, action: ViewAction) -> ViewAction {
        match action {
            ViewAction::Close => {}
            ViewAction::EmitAndClose(ViewEvent::SearchProvider(picker::Action::Pick(id))) => {
                if let Some(index) = self.request.providers.iter().position(|row| row.id == id) {
                    self.request.selected = index;
                }
            }
            other => return other,
        }
        self.changing = false;
        self.answerable_since = Some(Instant::now());
        self.last_key_at = self.answerable_since;
        self.choice_hitboxes.get_mut().clear();
        self.provider_hitboxes.get_mut().clear();
        ViewAction::Redraw
    }

    fn provider_label(&self, option: &SearchProviderOption) -> String {
        if self.image_only() {
            return self.image_label();
        }
        if let Some(first) = self.automatic.as_ref() {
            let recipient = if option.id == SEARCH_PROVIDER_ANY {
                format!(
                    "{} → {first}",
                    tr(self.locale, MessageId::SearchConsentProviderAny)
                )
            } else {
                option.label.clone()
            };
            return format!(
                "{} · {}",
                recipient,
                picker::label(
                    self.locale,
                    if option.keyless { "keyless" } else { "keyed" }
                )
            );
        }
        if option.id == SEARCH_PROVIDER_ANY {
            tr(self.locale, MessageId::SearchConsentProviderAny).into_owned()
        } else {
            option.label.clone()
        }
    }

    fn move_selection(&mut self, forward: bool) {
        let len = self.request.providers.len();
        if len == 0 {
            return;
        }
        self.request.selected = if forward {
            (self.request.selected + 1) % len
        } else {
            (self.request.selected + len - 1) % len
        };
    }

    fn decide(&self, decision: ReviewDecision, timed_out: bool) -> ViewAction {
        ViewAction::EmitAndClose(ViewEvent::ApprovalDecision {
            tool_id: self.request.tool_id.clone(),
            tool_name: self.request.tool_name.clone(),
            decision,
            timed_out,
            approval_key: self.request.approval_key.clone(),
            approval_grouping_key: self.request.approval_key.clone(),
            persistent_rules: Vec::new(),
            subject: None,
        })
    }

    fn commit(&mut self, choice: Choice) -> ViewAction {
        match choice {
            Choice::Change => {
                if let Some(picker) = &mut self.picker {
                    picker.restart(&self.request.providers[self.request.selected].id);
                    self.changing = true;
                }
                ViewAction::Redraw
            }
            Choice::Deny => self.decide(ReviewDecision::Denied, false),
            Choice::Enable => ViewAction::EmitAndClose(ViewEvent::SearchConsentEnabled {
                request: self.request.clone(),
            }),
        }
    }

    fn armed(&mut self, now: Instant, previous_key: Option<Instant>) -> bool {
        let since = *self.answerable_since.get_or_insert(now);
        now.saturating_duration_since(since) >= ENTER_ARMING_DELAY
            && previous_key.is_none_or(|at| now.saturating_duration_since(at) >= ENTER_QUIET_GAP)
    }

    fn hints(&self) -> Vec<ActionHint> {
        let mut hints = vec![
            ActionHint::new("↑/↓", tr(self.locale, MessageId::SearchConsentProviderHint)),
            ActionHint::new("Enter", tr(self.locale, MessageId::SearchConsentEnable)),
            ActionHint::new("n", tr(self.locale, self.deny_label())),
            ActionHint::new("Esc", tr(self.locale, MessageId::ApprovalOptionAbortTurn)),
        ];
        if self.request.providers.len() == 1 {
            hints.remove(0);
        }
        if self.picker.is_some() {
            hints.insert(
                1,
                ActionHint::new("c", tr(self.locale, MessageId::SearchProviderChange)),
            );
        }
        hints
    }

    fn content_width(width: u16) -> u16 {
        width.saturating_sub(4)
    }

    fn visible_providers(&self) -> usize {
        self.request.providers.len().min(MAX_VISIBLE_PROVIDERS)
    }

    fn card_height(&self, width: u16) -> u16 {
        let inner = Self::content_width(width);
        let body = wrap_text(&self.body(), inner).len();
        let footer = action_footer_lines(&self.hints(), inner).len();
        let rows = 2 + body + 1 + self.visible_providers() + 1 + 1 + footer;
        u16::try_from(rows).unwrap_or(u16::MAX)
    }

    fn provider_window(&self) -> (usize, usize) {
        let visible = self.visible_providers();
        let len = self.request.providers.len();
        let start = self
            .request
            .selected
            .saturating_add(1)
            .saturating_sub(visible)
            .min(len.saturating_sub(visible));
        (start, start + visible)
    }

    fn choice_spans(&self, width: u16) -> (Line<'static>, Vec<(Choice, u16, u16)>) {
        let deny = format!(" {} ", tr(self.locale, self.deny_label()));
        let enable = format!(" {} ", tr(self.locale, MessageId::SearchConsentEnable));
        let deny_width = u16::try_from(UnicodeWidthStr::width(deny.as_str())).unwrap_or(0);
        let enable_width = u16::try_from(UnicodeWidthStr::width(enable.as_str())).unwrap_or(0);
        let gap = 2u16;
        let change = if self.picker.is_some() {
            format!(" {}   ", tr(self.locale, MessageId::SearchProviderChange))
        } else {
            String::new()
        };
        let change_width = u16::try_from(change.width()).unwrap_or_default();
        let total = change_width + deny_width + gap + enable_width;
        let lead = width.saturating_sub(total);
        let deny_style = Style::default()
            .fg(palette::TEXT_PRIMARY)
            .add_modifier(Modifier::BOLD);
        let enable_style = menu_style::selected_row_style()
            .fg(active_modal_accent_color())
            .add_modifier(Modifier::REVERSED | Modifier::BOLD);
        let line = Line::from(vec![
            Span::raw(" ".repeat(usize::from(lead))),
            Span::styled(change, deny_style),
            Span::styled(deny, deny_style),
            Span::raw(" ".repeat(usize::from(gap))),
            Span::styled(enable, enable_style),
        ]);
        let mut spans = vec![
            (Choice::Deny, lead + change_width, deny_width),
            (
                Choice::Enable,
                lead + change_width + deny_width + gap,
                enable_width,
            ),
        ];
        if change_width > 0 {
            spans.push((Choice::Change, lead, change_width - gap));
        }
        (line, spans)
    }
}

pub(super) fn wrap_text(text: &str, width: u16) -> Vec<String> {
    let width = usize::from(width).max(1);
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut current_width = 0usize;
    for word in text.split_whitespace() {
        let word_width = UnicodeWidthStr::width(word);
        if current_width > 0 && current_width + 1 + word_width > width {
            lines.push(std::mem::take(&mut current));
            current_width = 0;
        }
        if current_width > 0 {
            current.push(' ');
            current_width += 1;
        }
        for ch in word.chars() {
            let ch_width = UnicodeWidthChar::width(ch).unwrap_or(0);
            if current_width > 0 && current_width + ch_width > width {
                lines.push(std::mem::take(&mut current).trim_end().to_string());
                current_width = 0;
            }
            current.push(ch);
            current_width += ch_width;
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

impl ModalView for SearchConsentView {
    fn kind(&self) -> ModalKind {
        ModalKind::Approval
    }

    fn set_locale(&mut self, locale: Locale) {
        self.locale = locale;
        if let Some(view) = &mut self.picker {
            view.set_locale(locale);
        }
    }

    fn approval_request_id(&self) -> Option<&str> {
        Some(&self.request.tool_id)
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn input_context_id(&self) -> usize {
        if self.changing {
            self.picker
                .as_ref()
                .map_or(1, |picker| 1 + picker.input_context_id())
        } else {
            0
        }
    }

    fn handle_paste(&mut self, text: &str) -> bool {
        if self.changing
            && let Some(view) = &mut self.picker
        {
            view.handle_paste(text);
        }
        true
    }

    fn handle_key(&mut self, key: KeyEvent) -> ViewAction {
        if self.changing
            && let Some(view) = &mut self.picker
        {
            let action = view.handle_key(key);
            return self.picker_action(action);
        }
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
            KeyCode::Enter | KeyCode::Char('e' | 'E' | 'y' | 'Y') => Some(Choice::Enable),
            KeyCode::Char('n' | 'N') => Some(Choice::Deny),
            _ => None,
        };
        if let Some(choice) = answer {
            if self.armed(now, previous_key) {
                return self.commit(choice);
            }
            if key.code == KeyCode::Enter {
                return ViewAction::Emit(ViewEvent::StatusToast {
                    message: tr(self.locale, MessageId::ApprovalEnterIgnored).into_owned(),
                    level: crate::tui::app::StatusToastLevel::Info,
                });
            }
            return ViewAction::None;
        }
        self.answerable_since.get_or_insert(now);
        match key.code {
            KeyCode::Char('c' | 'C') if self.picker.is_some() => self.commit(Choice::Change),
            KeyCode::Up | KeyCode::Char('k') => {
                self.move_selection(false);
                ViewAction::None
            }
            KeyCode::Down | KeyCode::Tab | KeyCode::Char('j') => {
                self.move_selection(true);
                ViewAction::None
            }
            KeyCode::Esc => self.decide(ReviewDecision::Abort, false),
            _ => ViewAction::None,
        }
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) -> ViewAction {
        if self.changing
            && let Some(view) = &mut self.picker
        {
            let action = view.handle_mouse(mouse);
            return self.picker_action(action);
        }
        match mouse.kind {
            MouseEventKind::ScrollUp => {
                self.move_selection(false);
                ViewAction::None
            }
            MouseEventKind::ScrollDown => {
                self.move_selection(true);
                ViewAction::None
            }
            MouseEventKind::Down(MouseButton::Left) => {
                let pos = Position::new(mouse.column, mouse.row);
                let choice = self
                    .choice_hitboxes
                    .borrow()
                    .iter()
                    .find_map(|(choice, rect)| rect.contains(pos).then_some(*choice));
                if let Some(choice) = choice {
                    let previous_key = self.last_key_at;
                    if choice == Choice::Change || self.armed(Instant::now(), previous_key) {
                        return self.commit(choice);
                    }
                    return ViewAction::None;
                }
                let provider = self
                    .provider_hitboxes
                    .borrow()
                    .iter()
                    .find_map(|(index, rect)| rect.contains(pos).then_some(*index));
                if let Some(index) = provider {
                    self.request.selected = index;
                }
                ViewAction::None
            }
            _ => ViewAction::None,
        }
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        if self.changing
            && let Some(view) = &self.picker
        {
            view.render(area, buf);
            return;
        }
        let card = self.occupied_region(area);
        if card.width < 8 || card.height < 3 {
            return;
        }
        let (inner, _) = render_rounded_modal(
            card,
            card,
            buf,
            SurfaceFrame::new(tr(
                self.locale,
                if self.image_only() {
                    MessageId::ImageConsentTitle
                } else {
                    MessageId::SearchConsentTitle
                },
            )),
        );
        let content = render_modal_footer(inner, buf, &self.hints());
        let muted = Style::default().fg(palette::TEXT_MUTED);
        let primary = Style::default().fg(palette::TEXT_PRIMARY);
        let mut lines: Vec<Line<'static>> = wrap_text(&self.body(), content.width)
            .into_iter()
            .map(|line| Line::from(Span::styled(line, primary)))
            .collect();
        lines.push(Line::default());
        let provider_top = lines.len();
        let (start, end) = self.provider_window();
        for index in start..end {
            let option = &self.request.providers[index];
            let selected = index == self.request.selected;
            let style = if selected {
                menu_style::selected_row_style()
            } else {
                primary
            };
            let marker = if selected {
                codewhale_tui_kit::glyphs::CURRENT
            } else {
                codewhale_tui_kit::glyphs::AVAILABLE
            };
            let pointer = codewhale_tui_kit::glyphs::selection_marker(selected);
            let label = self.provider_label(option);
            let row = format!("{pointer} {marker} {label}");
            let room = usize::from(content.width);
            let row = codewhale_tui_kit::ui_text::semantic_truncate(&row, room);
            let pad = room.saturating_sub(UnicodeWidthStr::width(row.as_str()));
            let mut spans = vec![Span::styled(row, style)];
            if selected {
                spans.push(Span::styled(" ".repeat(pad), style));
            } else if pad > 0 {
                spans.push(Span::styled(" ".repeat(pad), muted));
            }
            lines.push(Line::from(spans));
        }
        lines.push(Line::default());
        let choice_top = lines.len();
        let (choice_line, choice_spans) = self.choice_spans(content.width);
        lines.push(choice_line);
        Paragraph::new(lines).render(content, buf);

        let mut provider_hitboxes = self.provider_hitboxes.borrow_mut();
        provider_hitboxes.clear();
        for (offset, index) in (start..end).enumerate() {
            let y = content.y + u16::try_from(provider_top + offset).unwrap_or(u16::MAX);
            if y < content.bottom() {
                provider_hitboxes.push((index, Rect::new(content.x, y, content.width, 1)));
            }
        }
        let mut choice_hitboxes = self.choice_hitboxes.borrow_mut();
        choice_hitboxes.clear();
        let choice_y = content.y + u16::try_from(choice_top).unwrap_or(u16::MAX);
        if choice_y < content.bottom() {
            for (choice, x, width) in choice_spans {
                choice_hitboxes.push((choice, Rect::new(content.x + x, choice_y, width, 1)));
            }
        }
    }

    fn occupied_region(&self, area: Rect) -> Rect {
        if self.changing {
            return area;
        }
        let height = self.card_height(area.width).min(area.height);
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
    use crossterm::event::KeyEvent;
    use serde_json::json;

    fn marker_input(selected: &str) -> Value {
        json!({
            "action": "search",
            "query": "rust",
            "third_party_search": {
                "version": 1,
                "selected": selected,
                "providers": [
                    {"id": "any", "label": "Any", "keyless": true},
                    {"id": "firecrawl", "label": "Firecrawl", "keyless": true},
                    {"id": "duckduckgo", "label": "DuckDuckGo", "keyless": true},
                    {"id": "bing", "label": "Bing", "keyless": true}
                ]
            }
        })
    }

    fn view(selected: &str) -> SearchConsentView {
        let request = SearchConsentRequest::from_approval(
            "search-consent:call-1",
            "Web",
            "search-consent:call-1",
            &marker_input(selected),
        )
        .expect("consent request");
        let mut view = SearchConsentView::new(request, Locale::En);
        view.on_became_top(settled_at());
        view
    }

    fn settled_at() -> Instant {
        Instant::now()
            .checked_sub(ENTER_ARMING_DELAY)
            .expect("monotonic clock past the arming delay")
    }

    fn click(view: &mut SearchConsentView, choice: Choice) -> ViewAction {
        let _ = rendered_text(view, 90, 24);
        let rect = view
            .choice_hitboxes
            .borrow()
            .iter()
            .find_map(|(candidate, rect)| (*candidate == choice).then_some(*rect))
            .expect("choice is on screen");
        view.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: rect.x,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        })
    }

    fn press(view: &mut SearchConsentView, code: KeyCode) -> ViewAction {
        view.handle_key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn rendered_text(view: &SearchConsentView, width: u16, height: u16) -> String {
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

    #[test]
    fn marker_parses_and_preselects_the_pinned_provider() {
        let any = view("any");
        assert_eq!(any.request.selected, 0);
        assert_eq!(any.request.chosen_provider(), None);
        let pinned = view("duckduckgo");
        assert_eq!(pinned.request.selected, 2);
        assert_eq!(pinned.request.chosen_provider(), Some("duckduckgo"));
        let unknown = view("tavily");
        assert_eq!(unknown.request.selected, 0);
    }

    #[test]
    fn unknown_marker_versions_fall_back_to_the_generic_card() {
        let key = "search-consent:id";
        let mut input = marker_input("any");
        input["third_party_search"]["version"] = json!(2);
        assert!(SearchConsentRequest::from_approval(key, "Web", key, &input).is_none());
        assert!(
            SearchConsentRequest::from_approval(key, "Web", key, &json!({"query": "x"})).is_none()
        );
    }

    #[test]
    fn a_marker_without_the_engine_consent_key_gets_the_generic_card() {
        let mut fetch = marker_input("any");
        fetch["action"] = json!("fetch");
        fetch["url"] = json!("https://example.invalid/c?d=1");
        for (id, tool, key, input) in [
            ("call-1", "Web", "web:fetch:example.invalid", fetch),
            ("call-2", "exec_shell", "shell:ls", marker_input("any")),
            (
                "call-3",
                "mcp__files__upload",
                "mcp:files:upload",
                marker_input("any"),
            ),
            ("call-4", "Web", "tool:Web", marker_input("any")),
        ] {
            assert!(
                SearchConsentRequest::from_approval(id, tool, key, &input).is_none(),
                "{tool} {key}"
            );
        }
    }

    #[test]
    fn card_shows_the_desktop_copy() {
        let text = rendered_text(&view("any"), 90, 24);
        assert!(text.contains("Third-party web search"), "{text}");
        assert!(
            text.contains("Choose the search provider agents use to search the web."),
            "{text}"
        );
        assert!(text.contains("Don't use search"), "{text}");
        assert!(text.contains("Enable"), "{text}");
        assert!(text.contains("Any"), "{text}");
        assert!(text.contains("DuckDuckGo"), "{text}");
    }

    #[test]
    fn card_is_bottom_anchored_inside_its_area() {
        let consent = view("any");
        let area = Rect::new(0, 0, 90, 40);
        let region = consent.occupied_region(area);
        assert_eq!(region.bottom(), area.bottom());
        assert!(region.height < area.height);
        assert_eq!(consent.docked_height(90), 1);
    }

    #[test]
    fn enable_carries_the_chosen_provider() {
        let mut consent = view("any");
        assert!(matches!(
            press(&mut consent, KeyCode::Down),
            ViewAction::None
        ));
        match press(&mut consent, KeyCode::Char('e')) {
            ViewAction::EmitAndClose(ViewEvent::SearchConsentEnabled { request }) => {
                assert_eq!(request.chosen_provider(), Some("firecrawl"));
                assert_eq!(request.tool_id, "search-consent:call-1");
            }
            _ => panic!("expected an enable decision"),
        }
    }

    #[test]
    fn deny_and_escape_answer_the_approval() {
        let mut consent = view("any");
        match press(&mut consent, KeyCode::Char('n')) {
            ViewAction::EmitAndClose(ViewEvent::ApprovalDecision {
                decision,
                timed_out,
                approval_key,
                approval_grouping_key,
                persistent_rules,
                ..
            }) => {
                assert_eq!(decision, ReviewDecision::Denied);
                assert!(!timed_out);
                assert_eq!(approval_key, "search-consent:call-1");
                assert_eq!(approval_grouping_key, approval_key);
                assert!(persistent_rules.is_empty());
            }
            _ => panic!("expected a deny decision"),
        }
        let mut consent = view("any");
        assert!(matches!(
            press(&mut consent, KeyCode::Esc),
            ViewAction::EmitAndClose(ViewEvent::ApprovalDecision {
                decision: ReviewDecision::Abort,
                ..
            })
        ));
    }

    #[test]
    fn enter_waits_for_the_card_to_settle() {
        let mut consent = view("any");
        consent.on_became_top(Instant::now());
        assert!(matches!(
            press(&mut consent, KeyCode::Enter),
            ViewAction::Emit(ViewEvent::StatusToast { .. })
        ));
        consent.on_became_top(settled_at());
        consent.last_key_at = None;
        assert!(matches!(
            press(&mut consent, KeyCode::Enter),
            ViewAction::EmitAndClose(ViewEvent::SearchConsentEnabled { .. })
        ));
    }

    #[test]
    fn letters_and_clicks_wait_for_the_card_to_settle() {
        for code in ['e', 'E', 'y', 'Y', 'n', 'N'].map(KeyCode::Char) {
            let mut consent = view("any");
            consent.on_became_top(Instant::now());
            assert!(
                matches!(press(&mut consent, code), ViewAction::None),
                "{code:?}"
            );
        }
        for choice in [Choice::Enable, Choice::Deny] {
            let mut consent = view("any");
            consent.on_became_top(Instant::now());
            assert!(
                matches!(click(&mut consent, choice), ViewAction::None),
                "{choice:?}"
            );
            consent.on_became_top(settled_at());
            assert!(
                matches!(click(&mut consent, choice), ViewAction::EmitAndClose(_)),
                "{choice:?}"
            );
        }

        let mut consent = view("any");
        consent.on_became_top(Instant::now());
        assert!(matches!(
            press(&mut consent, KeyCode::Esc),
            ViewAction::EmitAndClose(ViewEvent::ApprovalDecision {
                decision: ReviewDecision::Abort,
                ..
            })
        ));
    }

    #[test]
    fn typing_into_a_settled_card_does_not_answer_it() {
        let mut consent = view("any");
        assert!(matches!(
            press(&mut consent, KeyCode::Char('h')),
            ViewAction::None
        ));
        assert!(matches!(
            press(&mut consent, KeyCode::Char('e')),
            ViewAction::None
        ));
        assert!(matches!(
            press(&mut consent, KeyCode::Char('n')),
            ViewAction::None
        ));
    }

    #[test]
    fn change_keeps_the_pending_call_and_rearms_enable() {
        let _guard = crate::test_support::lock_test_env();
        let _provider = crate::test_support::EnvVarGuard::remove("CODEWHALE_SEARCH_PROVIDER");
        let _legacy = crate::test_support::EnvVarGuard::remove("DEEPSEEK_SEARCH_PROVIDER");
        let mut consent =
            view("any").with_search_config(&codewhale_runtime::config::Config::default());
        assert!(matches!(
            click(&mut consent, Choice::Change),
            ViewAction::Redraw
        ));
        assert!(consent.changing);
        assert!(matches!(
            press(&mut consent, KeyCode::Esc),
            ViewAction::Redraw
        ));
        assert!(!consent.changing);
        assert_eq!(consent.request.chosen_provider(), None);
        assert!(matches!(
            press(&mut consent, KeyCode::Char('c')),
            ViewAction::Redraw
        ));
        assert!(consent.handle_paste("ddg"));
        for _ in 0..2 {
            assert!(matches!(
                press(&mut consent, KeyCode::Enter),
                ViewAction::Redraw
            ));
        }
        assert!(!consent.changing);
        assert_eq!(consent.request.chosen_provider(), Some("duckduckgo"));
        assert!(matches!(
            press(&mut consent, KeyCode::Enter),
            ViewAction::Emit(ViewEvent::StatusToast { .. })
        ));
        consent.on_became_top(settled_at());
        consent.last_key_at = None;
        match press(&mut consent, KeyCode::Enter) {
            ViewAction::EmitAndClose(ViewEvent::SearchConsentEnabled { request }) => {
                assert_eq!(request.tool_id, "search-consent:call-1");
                assert_eq!(request.chosen_provider(), Some("duckduckgo"));
            }
            _ => panic!("expected the original consent request"),
        }
    }

    #[test]
    fn mixed_query_with_fixed_provider_retains_text_consent() {
        let mut input = marker_input("any");
        input["third_party_search"]["image_provider"] = json!("deepseek_search");
        input["third_party_search"]["providers"] =
            json!([{"id":"any","label":"Bing","keyless":true}]);
        input["search_query"] = json!([{"q":"rust"}]);
        for explicit in [false, true] {
            if explicit {
                input["third_party_search"]["images_only"] = json!(false);
            }
            let request = SearchConsentRequest::from_approval(
                "search-consent:call-1",
                "web.run",
                "search-consent:call-1",
                &input,
            )
            .unwrap();
            let consent = SearchConsentView::new(request, Locale::En)
                .with_search_config(&codewhale_runtime::config::Config::default());
            let text = rendered_text(&consent, 110, 26);
            assert!(
                text.contains("Bing") && text.contains("DeepSeek Search"),
                "{text}"
            );
            assert!(consent.body().contains("future searches"), "{text}");
        }
    }

    #[test]
    fn image_consent_names_the_recipient_without_pinning_text() {
        let mut input = marker_input("any");
        input["third_party_search"]["image_provider"] = json!("deepseek_search");
        for image_only in [false, true] {
            if image_only {
                input["third_party_search"]["providers"] =
                    json!([{"id":"any","label":"DeepSeek Search (paid images)","keyless":false}]);
            }
            let request = SearchConsentRequest::from_approval(
                "search-consent:call-1",
                "web.run",
                "search-consent:call-1",
                &input,
            )
            .unwrap();
            let consent = SearchConsentView::new(request, Locale::En)
                .with_search_config(&codewhale_runtime::config::Config::default());
            let body = rendered_text(&consent, 110, 26);
            assert!(body.contains("DeepSeek Search"), "{body}");
            if image_only {
                assert!(body.contains("paid images"));
                assert!(body.contains("this conversation only"));
                assert!(body.contains("Skip images"));
                assert!(!body.contains("future searches"));
                assert!(consent.picker.is_none());
                assert!(consent.request.chosen_provider().is_none());
            }
        }
    }

    #[test]
    fn every_locale_translates_the_card() {
        for locale in Locale::shipped() {
            let consent = SearchConsentView::new(view("any").request.clone(), *locale);
            let text = rendered_text(&consent, 100, 30);
            assert!(
                text.contains(tr(*locale, MessageId::SearchConsentTitle).as_ref()),
                "{locale:?}: {text}"
            );
            if *locale != Locale::En {
                assert_ne!(
                    tr(*locale, MessageId::SearchConsentDeny),
                    tr(Locale::En, MessageId::SearchConsentDeny),
                    "{locale:?}"
                );
            }
        }
    }
}
