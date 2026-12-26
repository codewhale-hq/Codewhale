use std::collections::{HashMap, HashSet};

use codewhale_localization::MessageId;
use serde_json::Value;

use super::tool_routing::{RestoredToolResult, restored_tool_cell};
use crate::tui::app::{App, ToolDetailRecord};
use crate::tui::history::{HistoryCell, ToolCell, ToolStatus};

#[derive(Clone, Copy, PartialEq, Eq)]
enum CardKind {
    Permission,
    Question,
}

struct Card {
    kind: CardKind,
    turn: String,
    request: Value,
    index: Option<usize>,
    order: usize,
    shown: bool,
    answer: Option<Answered>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Answered {
    Allowed,
    Denied,
    Replied,
}

pub(crate) enum OpenRequest {
    Permission { id: String, request: Value },
    Question { id: String, request: Value },
}

enum Body {
    User,
    Assistant,
    Thinking,
    Note,
    Failure,
    Tool { name: String, input: Value },
}

struct Row {
    index: Option<usize>,
    turn: String,
    live: bool,
    text: String,
    body: Body,
}

#[derive(Default)]
pub(crate) struct ThreadView {
    pub computer: String,
    pub folder: Option<String>,
    rows: HashMap<String, Row>,
    cards: HashMap<String, Card>,
    settled: HashSet<String>,
    turn: Option<String>,
    length: usize,
    opened: usize,
    unannounced: bool,
    pub stopping: bool,
    pub read_only: bool,
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

impl ThreadView {
    pub(crate) fn new(computer: String, length: usize) -> Self {
        Self {
            computer,
            length,
            ..Self::default()
        }
    }

    pub(crate) fn working(&self) -> bool {
        self.turn.is_some()
    }

    pub(crate) fn turn(&self) -> Option<&str> {
        self.turn.as_deref()
    }

    pub(crate) fn next_request(&mut self) -> Option<OpenRequest> {
        if self.stopping || self.read_only {
            return None;
        }
        let (id, card) = self
            .cards
            .iter_mut()
            .filter(|(_, card)| card.answer.is_none())
            .min_by_key(|(_, card)| card.order)?;
        card.shown = true;
        let (id, request) = (id.clone(), card.request.clone());
        Some(match card.kind {
            CardKind::Permission => OpenRequest::Permission { id, request },
            CardKind::Question => OpenRequest::Question { id, request },
        })
    }

    pub(crate) fn wants_answer(&self, id: &str) -> bool {
        !self.stopping && self.cards.get(id).is_some_and(|card| card.answer.is_none())
    }

    pub(crate) fn decided(&mut self, id: &str, allow: bool) {
        self.answer(
            id,
            Some(if allow {
                Answered::Allowed
            } else {
                Answered::Denied
            }),
        );
    }

    pub(crate) fn replied(&mut self, id: &str) {
        self.answer(id, Some(Answered::Replied));
    }

    pub(crate) fn unanswered(&mut self, id: &str) {
        self.answer(id, None);
    }

    fn answer(&mut self, id: &str, answer: Option<Answered>) {
        if let Some(card) = self.cards.get_mut(id) {
            card.answer = answer;
        }
    }

    pub(crate) fn take_new_request(&mut self) -> bool {
        std::mem::take(&mut self.unannounced) && !self.cards.is_empty()
    }

    pub(crate) fn apply_engine(&mut self, app: &mut App, event: &Value) {
        let payload = &event["payload"];
        let turn = text(&event["turn_id"]).to_string();
        match text(&event["event"]) {
            "turn.started" => {
                self.turn = Some(turn);
                self.stopping = false;
            }
            "turn.completed" => self.finish_turn(app, &turn, &payload["turn"]),
            "item.started" => self.item(app, turn, payload, true),
            "item.delta" => self.delta(app, turn, text(&event["item_id"]), payload),
            "item.completed" | "item.failed" | "item.interrupted" | "item.canceled" => {
                self.item(app, turn, payload, false);
            }
            "approval.required" => {
                let id = payload["approval_id"].as_str().or(payload["id"].as_str());
                self.open_card(app, CardKind::Permission, id, turn, payload);
            }
            "approval.timeout" => {
                self.settle(
                    app,
                    text(&payload["approval_id"]),
                    MessageId::CloudCardExpired,
                );
            }
            "approval.decided" => {
                let outcome = if payload["timeout"] == true || payload["cancelled"] == true {
                    MessageId::CloudCardExpired
                } else {
                    self.decision(text(&payload["approval_id"]), &payload["decision"])
                };
                self.settle(app, text(&payload["approval_id"]), outcome);
            }
            "user_input.required" => self.open_card(
                app,
                CardKind::Question,
                payload["id"].as_str(),
                turn,
                payload,
            ),
            "user_input.answered" => {
                let outcome = self.reply(input_id(payload));
                self.settle(app, input_id(payload), outcome);
            }
            "user_input.canceled" => {
                self.settle(app, input_id(payload), MessageId::CloudCardExpired);
            }
            _ => {}
        }
    }

    pub(crate) fn apply_platform(&mut self, app: &mut App, event: &Value) {
        if event["type"] == "approval.answered" && event["state"] == "confirmed" {
            let id = text(&event["approvalId"]);
            let outcome = if matches!(event["decision"].as_str(), None | Some("answer")) {
                self.reply(id)
            } else {
                self.decision(id, &event["decision"])
            };
            self.settle(app, id, outcome);
        }
    }

    fn decision(&self, id: &str, decision: &Value) -> MessageId {
        let allowed = text(decision).starts_with("allow");
        let answer = if allowed {
            Answered::Allowed
        } else {
            Answered::Denied
        };
        match (self.answered_elsewhere(id, answer), allowed) {
            (true, true) => MessageId::CloudCardAllowed,
            (true, false) => MessageId::CloudCardDenied,
            (false, true) => MessageId::CloudCardAllowedHere,
            (false, false) => MessageId::CloudCardDeniedHere,
        }
    }

    fn reply(&self, id: &str) -> MessageId {
        if self.answered_elsewhere(id, Answered::Replied) {
            MessageId::CloudCardAnswered
        } else {
            MessageId::CloudCardAnsweredHere
        }
    }

    fn answered_elsewhere(&self, id: &str, answer: Answered) -> bool {
        self.cards
            .get(id)
            .is_some_and(|card| card.shown && card.answer != Some(answer))
    }

    pub(crate) fn apply_pending(
        &mut self,
        app: &mut App,
        approvals: &[Value],
        inputs: &[Value],
        folder: Option<String>,
    ) {
        if folder.is_some() && folder != self.folder {
            self.folder = folder;
            let open: Vec<String> = self.cards.keys().cloned().collect();
            for id in open {
                self.draw_card(app, &id, None);
            }
        }
        for (kind, rows) in [
            (CardKind::Permission, approvals),
            (CardKind::Question, inputs),
        ] {
            for row in rows {
                let turn = text(&row["turn_id"]).to_string();
                self.open_card(app, kind, row["id"].as_str(), turn, row);
            }
        }
    }

    fn item(&mut self, app: &mut App, turn: String, payload: &Value, live: bool) {
        let item = &payload["item"];
        let id = text(&item["id"]);
        if id.is_empty() || !item["metadata"]["visibility"].is_null() {
            return;
        }
        let detail = item["detail"]
            .as_str()
            .filter(|detail| !detail.is_empty())
            .unwrap_or_else(|| text(&item["summary"]));
        let previous = self.rows.remove(id);
        let index = previous.as_ref().and_then(|row| row.index);
        let body = match text(&item["kind"]) {
            "user_message" => Body::User,
            "agent_message" => Body::Assistant,
            "agent_reasoning" => Body::Thinking,
            "error" => Body::Failure,
            "tool_call" | "file_change" | "command_execution" => {
                let (name, input) = tool_identity(payload, previous.as_ref());
                Body::Tool { name, input }
            }
            _ => Body::Note,
        };
        let content = match (&body, previous) {
            (Body::Tool { .. }, _) if live => String::new(),
            (Body::Note, _) if live => String::new(),
            (_, Some(row)) if detail.is_empty() => row.text,
            _ => detail.to_string(),
        };
        let row = Row {
            index,
            turn,
            live,
            text: content,
            body,
        };
        let status = text(&item["status"]);
        let failed = item["metadata"]["is_error"].as_bool().unwrap_or(false) || status == "failed";
        self.rows.insert(id.to_string(), row);
        self.draw_row(app, id, failed);
        if let Some(row) = self.rows.get(id)
            && let (Some(index), Body::Tool { name, input }) = (row.index, &row.body)
        {
            app.tool_details_by_cell.insert(
                index,
                ToolDetailRecord {
                    tool_id: id.to_string(),
                    tool_name: name.clone(),
                    input: input.clone(),
                    output: (!row.live).then(|| row.text.clone()),
                },
            );
        }
    }

    fn delta(&mut self, app: &mut App, turn: String, id: &str, payload: &Value) {
        let body = match text(&payload["kind"]) {
            "agent_message" => Body::Assistant,
            "agent_reasoning" => Body::Thinking,
            _ => return,
        };
        let row = self.rows.entry(id.to_string()).or_insert(Row {
            index: None,
            turn,
            live: true,
            text: String::new(),
            body,
        });
        if !row.live {
            return;
        }
        row.text.push_str(text(&payload["delta"]));
        self.draw_row(app, id, false);
    }

    fn draw_row(&mut self, app: &mut App, id: &str, failed: bool) {
        let Some(row) = self.rows.get(id) else {
            return;
        };
        let content = row.text.clone();
        let cell = match &row.body {
            Body::Tool { name, input } => {
                let result =
                    (!row.live && !(content.is_empty() && !failed)).then_some(RestoredToolResult {
                        execution: None,
                        content: &content,
                        is_error: Some(failed),
                    });
                let folder = std::path::PathBuf::from(self.folder.as_deref().unwrap_or("/"));
                let mut cell = restored_tool_cell(name, input, result, &folder, app.ui_locale);
                if row.live {
                    mark(&mut cell, ToolStatus::Running);
                }
                cell
            }
            _ if content.trim().is_empty() => return,
            Body::User => HistoryCell::User { content },
            Body::Assistant => HistoryCell::Assistant {
                content,
                streaming: row.live,
            },
            Body::Thinking => HistoryCell::Thinking {
                content,
                streaming: row.live,
                duration_secs: None,
            },
            Body::Note => HistoryCell::System { content },
            Body::Failure => failure_cell(content),
        };
        let index = row.index;
        let index = self.place(app, index, cell);
        if let Some(row) = self.rows.get_mut(id) {
            row.index = index;
        }
    }

    fn open_card(
        &mut self,
        app: &mut App,
        kind: CardKind,
        id: Option<&str>,
        turn: String,
        request: &Value,
    ) {
        let Some(id) = id.filter(|id| !id.is_empty()) else {
            return;
        };
        if self.settled.contains(id) || self.cards.contains_key(id) {
            return;
        }
        self.opened += 1;
        self.cards.insert(
            id.to_string(),
            Card {
                kind,
                turn,
                request: request.clone(),
                index: None,
                order: self.opened,
                shown: false,
                answer: None,
            },
        );
        self.unannounced = true;
        self.draw_card(app, id, None);
    }

    fn settle(&mut self, app: &mut App, id: &str, outcome: MessageId) {
        if id.is_empty() || !self.settled.insert(id.to_string()) {
            return;
        }
        self.draw_card(app, id, Some(outcome));
        self.cards.remove(id);
    }

    fn draw_card(&mut self, app: &mut App, id: &str, outcome: Option<MessageId>) {
        let Some(card) = self.cards.get(id) else {
            return;
        };
        let content = self.card_text(app, card, outcome);
        let index = card.index;
        let index = self.place(app, index, HistoryCell::System { content });
        if let Some(card) = self.cards.get_mut(id) {
            card.index = index;
        }
    }

    fn card_text(&self, app: &App, card: &Card, outcome: Option<MessageId>) -> String {
        let place = app
            .tr(MessageId::CloudCardPlace)
            .replace("{computer}", &self.computer);
        let title = app.tr(match card.kind {
            CardKind::Permission => MessageId::CloudCardPermission,
            CardKind::Question => MessageId::CloudCardQuestion,
        });
        let mut lines = vec![format!("{title} · {place}")];
        match card.kind {
            CardKind::Permission => lines.extend(permission_lines(&card.request)),
            CardKind::Question => lines.extend(question_lines(&card.request["request"])),
        }
        if card.kind == CardKind::Permission
            && let Some(folder) = &self.folder
        {
            lines.push(
                app.tr(MessageId::CloudCardFolder)
                    .replace("{folder}", folder),
            );
        }
        let outcome = outcome.or_else(|| {
            self.read_only
                .then_some(MessageId::CloudCardAnswerElsewhere)
        });
        lines.extend(outcome.map(|outcome| app.tr(outcome).into_owned()));
        lines.join("\n")
    }

    fn finish_turn(&mut self, app: &mut App, turn: &str, record: &Value) {
        self.turn = None;
        self.stopping = false;
        let open: Vec<String> = self
            .cards
            .iter()
            .filter(|(_, card)| card.turn == turn)
            .map(|(id, _)| id.clone())
            .collect();
        for id in open {
            self.settle(app, &id, MessageId::CloudCardExpired);
        }
        let live: Vec<String> = self
            .rows
            .iter()
            .filter(|(_, row)| row.live && row.turn == turn)
            .map(|(id, _)| id.clone())
            .collect();
        for id in live {
            if let Some(row) = self.rows.get_mut(&id) {
                row.live = false;
            }
            self.draw_row(app, &id, false);
        }
        if let Some(error) = record["error"].as_str().filter(|error| !error.is_empty()) {
            self.place(app, None, failure_cell(error.to_string()));
        }
        for row in self.rows.values_mut().filter(|row| row.turn == turn) {
            row.text = String::new();
        }
    }

    fn place(&mut self, app: &mut App, index: Option<usize>, cell: HistoryCell) -> Option<usize> {
        let had = index.is_some();
        let before = app.history.len();
        let shifted = self.follow_folds(before);
        let index = index.and_then(|index| shift(index, shifted));
        if had {
            let index = index?;
            *app.history.get_mut(index)? = cell;
            app.bump_history_cell(index);
            app.needs_redraw = true;
            return Some(index);
        }
        app.add_message(cell);
        app.needs_redraw = true;
        let after = app.history.len();
        self.length = before + 1;
        self.follow_folds(after);
        after.checked_sub(1)
    }

    fn follow_folds(&mut self, now: usize) -> usize {
        let mut shifted = 0;
        while now + shifted < self.length {
            shifted += App::HISTORY_FOLD_BATCH - 1;
        }
        self.length = now;
        if shifted > 0 {
            for index in self
                .rows
                .values_mut()
                .map(|row| &mut row.index)
                .chain(self.cards.values_mut().map(|card| &mut card.index))
            {
                *index = index.and_then(|index| shift(index, shifted));
            }
        }
        shifted
    }
}

fn shift(index: usize, by: usize) -> Option<usize> {
    if by == 0 {
        return Some(index);
    }
    index.checked_sub(by).filter(|index| *index > 0)
}

fn input_id(payload: &Value) -> &str {
    payload["input_id"]
        .as_str()
        .unwrap_or_else(|| text(&payload["id"]))
}

fn failure_cell(message: String) -> HistoryCell {
    HistoryCell::Error {
        message,
        severity: codewhale_error_taxonomy::ErrorSeverity::Error,
        code: None,
    }
}

fn tool_identity(payload: &Value, previous: Option<&Row>) -> (String, Value) {
    let item = &payload["item"];
    let metadata = &item["metadata"];
    let known = match previous.map(|row| &row.body) {
        Some(Body::Tool { name, input }) => Some((name, input)),
        _ => None,
    };
    let name = metadata["tool_name"]
        .as_str()
        .or(payload["tool"]["name"].as_str())
        .map(str::to_string)
        .or_else(|| known.map(|(name, _)| name.clone()))
        .unwrap_or_else(|| {
            match text(&item["kind"]) {
                "command_execution" => "exec_shell",
                "file_change" => "apply_patch",
                _ => "tool",
            }
            .to_string()
        });
    let input = match &metadata["tool_input"] {
        Value::String(raw) => serde_json::from_str(raw).ok(),
        Value::Null => None,
        value => Some(value.clone()),
    }
    .or_else(|| Some(payload["tool"]["input"].clone()).filter(|input| !input.is_null()))
    .or_else(|| known.map(|(_, input)| input.clone()))
    .unwrap_or_else(|| Value::Object(serde_json::Map::new()));
    (name, input)
}

pub(crate) fn tool_input(request: &Value) -> Value {
    match &request["input"] {
        Value::String(raw) => serde_json::from_str(raw).unwrap_or(Value::Null),
        value => value.clone(),
    }
}

fn permission_lines(request: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    let input = tool_input(request);
    let what = ["command", "path", "file_path", "url"]
        .into_iter()
        .find_map(|key| input[key].as_str())
        .or_else(|| request["summary"].as_str())
        .unwrap_or_default();
    let tool = text(&request["tool_name"]);
    lines.push(if what.is_empty() {
        tool.to_string()
    } else {
        format!("{tool}: {what}")
    });
    for key in ["intent_summary", "description"] {
        if let Some(line) = request[key]
            .as_str()
            .filter(|line| !line.is_empty() && *line != what)
        {
            lines.push(line.to_string());
            break;
        }
    }
    lines
}

fn question_lines(request: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    for question in request["questions"].as_array().into_iter().flatten() {
        lines.push(text(&question["question"]).to_string());
        if let Some(detail) = question["detail"]
            .as_str()
            .filter(|detail| !detail.is_empty())
        {
            lines.push(detail.to_string());
        }
        for (number, option) in question["options"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let label = text(&option["label"]);
            let description = text(&option["description"]);
            lines.push(if description.is_empty() {
                format!("  {}. {label}", number + 1)
            } else {
                format!("  {}. {label}: {description}", number + 1)
            });
        }
    }
    lines
}

fn mark(cell: &mut HistoryCell, status: ToolStatus) {
    let HistoryCell::Tool(tool) = cell else {
        return;
    };
    match tool {
        ToolCell::Exec(cell) => cell.status = status,
        ToolCell::Exploring(cell) => {
            for entry in &mut cell.entries {
                entry.status = status;
            }
        }
        ToolCell::PatchSummary(cell) => cell.status = status,
        ToolCell::Review(cell) => cell.status = status,
        ToolCell::Mcp(cell) => cell.status = status,
        ToolCell::WebSearch(cell) => cell.status = status,
        ToolCell::Generic(cell) => cell.status = status,
        ToolCell::PlanUpdate(_) | ToolCell::ViewImage(_) | ToolCell::DataDisplay(_) => {}
    }
}
