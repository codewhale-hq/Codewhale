use std::any::Any;
use std::collections::BTreeMap;
use std::fs;
use std::io::{Stdout, Write};
use std::path::{Component, Path, PathBuf};

use anyhow::Result;
use codewhale_config::AppMode;
use codewhale_engine::core::engine::EngineHandle;
use codewhale_execpolicy::ApprovalMode;
use codewhale_palette as palette;
use codewhale_runtime::config::Config;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};
use ratatui::{
    Terminal,
    buffer::Buffer,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Paragraph, Widget, Wrap},
};
use serde::{Deserialize, Serialize};
use tempfile::Builder;

use crate::tui::app::{App, StatusToastLevel};
use crate::tui::color_compat::ColorCompatBackend;
use crate::tui::external_editor::{EditorOutcome, spawn_editor_for_path};
use crate::tui::history::HistoryCell;
use crate::tui::views::{
    ActionHint, ModalKind, ModalView, SurfaceFrame, ViewAction, ViewEvent, action_footer_lines,
    centered_modal_area, render_modal_rule, render_panel_scroll_rail, render_rounded_modal,
    render_wrapped_detail,
};

pub(crate) const PANEL_COMMAND_PREFIX: &str = "__plan_artifact:";
const PANEL_CMD_EDIT: &str = "__plan_artifact:edit";
const PANEL_CMD_BUILD_ASK: &str = "__plan_artifact:build:ask";
const PANEL_CMD_BUILD_ACCEPT_EDITS: &str = "__plan_artifact:build:accept-edits";
const PANEL_CMD_BUILD_AUTO: &str = "__plan_artifact:build:auto";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlanStep {
    pub index: usize,
    pub number: usize,
    pub title: String,
    pub checked: Option<bool>,
    pub line_number: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PlanNotes {
    #[serde(default)]
    pub notes: BTreeMap<usize, Vec<String>>,
}

impl PlanNotes {
    pub(crate) fn total_count(&self) -> usize {
        self.notes.values().map(Vec::len).sum()
    }

    pub(crate) fn for_step(&self, step_index: usize) -> &[String] {
        self.notes
            .get(&step_index)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub(crate) fn add(&mut self, step_index: usize, note: String) {
        let trimmed = note.trim();
        if trimmed.is_empty() {
            return;
        }
        self.notes
            .entry(step_index)
            .or_default()
            .push(trimmed.to_string());
    }

    pub(crate) fn pop(&mut self, step_index: usize) -> Option<String> {
        let entry = self.notes.get_mut(&step_index)?;
        let popped = entry.pop();
        if entry.is_empty() {
            self.notes.remove(&step_index);
        }
        popped
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlanViewMode {
    Steps,
    Raw,
}

pub(crate) fn validate_session_id(session_id: &str) -> Result<&str, String> {
    let trimmed = session_id.trim();
    if trimmed.is_empty() || trimmed != session_id {
        return Err("Invalid session id".to_string());
    }
    if trimmed.contains('\0') || trimmed.contains('/') || trimmed.contains('\\') {
        return Err("Session id contains path separator".to_string());
    }
    let mut components = Path::new(trimmed).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => Ok(trimmed),
        _ => Err("Invalid session id path component".to_string()),
    }
}

pub(crate) fn plan_artifact_dir(session_id: &str) -> Result<PathBuf, String> {
    let valid = validate_session_id(session_id)?;
    let home = codewhale_config::codewhale_home().map_err(|err| err.to_string())?;
    Ok(home.join("sessions").join(valid))
}

pub(crate) fn plan_markdown_path(session_id: &str) -> Result<PathBuf, String> {
    Ok(plan_artifact_dir(session_id)?.join("plan.md"))
}

pub(crate) fn plan_notes_path(session_id: &str) -> Result<PathBuf, String> {
    Ok(plan_artifact_dir(session_id)?.join("plan.notes.json"))
}

fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| format!("Path has no parent directory: {}", path.display()))?;
    fs::create_dir_all(parent)
        .map_err(|err| format!("Failed to create {}: {err}", parent.display()))?;
    if let Ok(meta) = fs::symlink_metadata(path)
        && meta.file_type().is_symlink()
    {
        return Err(format!(
            "Refusing to write through symlink: {}",
            path.display()
        ));
    }
    let mut tmp = Builder::new()
        .prefix(".plan-")
        .suffix(".tmp")
        .tempfile_in(parent)
        .map_err(|err| format!("Failed to create temp file in {}: {err}", parent.display()))?;
    tmp.write_all(bytes)
        .map_err(|err| format!("Failed to write temp file: {err}"))?;
    tmp.as_file()
        .sync_all()
        .map_err(|err| format!("Failed to sync temp file: {err}"))?;
    tmp.persist(path)
        .map_err(|err| format!("Failed to persist {}: {}", path.display(), err.error))?;
    Ok(())
}

pub(crate) fn save_plan_markdown(session_id: &str, markdown: &str) -> Result<PathBuf, String> {
    let path = plan_markdown_path(session_id)?;
    atomic_write_bytes(&path, markdown.as_bytes())?;
    Ok(path)
}

pub(crate) fn load_plan_markdown(session_id: &str) -> Result<Option<String>, String> {
    let path = plan_markdown_path(session_id)?;
    if !path.exists() {
        return Ok(None);
    }
    if let Ok(meta) = fs::symlink_metadata(&path)
        && meta.file_type().is_symlink()
    {
        return Err(format!("Refusing to read symlink: {}", path.display()));
    }
    fs::read_to_string(&path)
        .map(Some)
        .map_err(|err| format!("Failed to read {}: {err}", path.display()))
}

pub(crate) fn save_plan_notes(session_id: &str, notes: &PlanNotes) -> Result<PathBuf, String> {
    let path = plan_notes_path(session_id)?;
    let bytes = serde_json::to_vec_pretty(notes)
        .map_err(|err| format!("Failed to serialize plan notes: {err}"))?;
    atomic_write_bytes(&path, &bytes)?;
    Ok(path)
}

pub(crate) fn load_plan_notes(session_id: &str) -> Result<PlanNotes, String> {
    let path = plan_notes_path(session_id)?;
    if !path.exists() {
        return Ok(PlanNotes::default());
    }
    if let Ok(meta) = fs::symlink_metadata(&path)
        && meta.file_type().is_symlink()
    {
        return Err(format!("Refusing to read symlink: {}", path.display()));
    }
    let raw = fs::read_to_string(&path)
        .map_err(|err| format!("Failed to read {}: {err}", path.display()))?;
    serde_json::from_str(&raw).map_err(|err| format!("Failed to parse {}: {err}", path.display()))
}

fn parse_list_item(line: &str) -> Option<(Option<bool>, String)> {
    let trimmed = line.trim_start();
    if let Some(rest) = trimmed
        .strip_prefix("- [ ] ")
        .or_else(|| trimmed.strip_prefix("* [ ] "))
        .or_else(|| trimmed.strip_prefix("+ [ ] "))
    {
        let title = rest.trim();
        return (!title.is_empty()).then(|| (Some(false), title.to_string()));
    }
    if let Some(rest) = trimmed
        .strip_prefix("- [x] ")
        .or_else(|| trimmed.strip_prefix("- [X] "))
        .or_else(|| trimmed.strip_prefix("* [x] "))
        .or_else(|| trimmed.strip_prefix("* [X] "))
        .or_else(|| trimmed.strip_prefix("+ [x] "))
        .or_else(|| trimmed.strip_prefix("+ [X] "))
    {
        let title = rest.trim();
        return (!title.is_empty()).then(|| (Some(true), title.to_string()));
    }
    if let Some(rest) = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))
    {
        let title = rest.trim();
        return (!title.is_empty()).then(|| (None, title.to_string()));
    }
    let digit_len = trimmed.bytes().take_while(u8::is_ascii_digit).count();
    if digit_len > 0 {
        let after_digits = &trimmed[digit_len..];
        if let Some(rest) = after_digits
            .strip_prefix(". ")
            .or_else(|| after_digits.strip_prefix(") "))
        {
            let title = rest.trim();
            return (!title.is_empty()).then(|| (None, title.to_string()));
        }
    }
    None
}

pub(crate) fn parse_plan_steps(markdown: &str) -> Vec<PlanStep> {
    let mut steps = Vec::new();
    let mut in_fence = false;
    for (idx, line) in markdown.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if let Some((checked, title)) = parse_list_item(line) {
            let index = steps.len();
            steps.push(PlanStep {
                index,
                number: index + 1,
                title,
                checked,
                line_number: idx + 1,
            });
        }
    }
    if !steps.is_empty() {
        return steps;
    }

    in_fence = false;
    for (idx, line) in markdown.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if trimmed.starts_with('#') {
            let title = trimmed.trim_start_matches('#').trim();
            if !title.is_empty() {
                let index = steps.len();
                steps.push(PlanStep {
                    index,
                    number: index + 1,
                    title: title.to_string(),
                    checked: None,
                    line_number: idx + 1,
                });
            }
        }
    }
    if !steps.is_empty() {
        return steps;
    }

    in_fence = false;
    let mut in_paragraph = false;
    for (idx, line) in markdown.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            in_paragraph = false;
            continue;
        }
        if in_fence || trimmed.is_empty() {
            in_paragraph = false;
            continue;
        }
        if !in_paragraph {
            in_paragraph = true;
            let index = steps.len();
            steps.push(PlanStep {
                index,
                number: index + 1,
                title: trimmed.to_string(),
                checked: None,
                line_number: idx + 1,
            });
        }
    }
    steps
}

pub(crate) fn compose_execution_plan(
    markdown: &str,
    steps: &[PlanStep],
    notes: &PlanNotes,
) -> String {
    let base = markdown.trim();
    if notes.total_count() == 0 {
        return base.to_string();
    }
    let mut out = base.to_string();
    out.push_str("\n\n## Review Notes\n");
    for (step_idx, step_notes) in &notes.notes {
        let label = steps
            .get(*step_idx)
            .map(|step| format!("Step {} ({})", step.number, step.title))
            .unwrap_or_else(|| format!("Step {}", step_idx + 1));
        for note in step_notes {
            out.push_str(&format!("- {label}: {note}\n"));
        }
    }
    out.trim_end().to_string()
}

fn sanitize_pasted_note(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last_was_space = false;
    for ch in text.chars() {
        if matches!(ch, '\n' | '\r' | '\t') {
            if !last_was_space {
                out.push(' ');
                last_was_space = true;
            }
        } else if !ch.is_control() {
            out.push(ch);
            last_was_space = false;
        }
    }
    out
}

fn char_to_byte_index(text: &str, char_idx: usize) -> usize {
    text.char_indices()
        .nth(char_idx)
        .map_or(text.len(), |(byte_idx, _)| byte_idx)
}

fn latest_plan_candidate_from_app(app: &App) -> Option<String> {
    if let Some(pending) = app.pending_plan_handoff.as_ref()
        && app.current_session_id.as_deref() == Some(pending.session_id.as_str())
        && !pending.text.trim().is_empty()
    {
        return Some(pending.text.clone());
    }
    app.history.iter().rev().find_map(|cell| match cell {
        HistoryCell::Assistant {
            content,
            streaming: false,
        } if !content.trim().is_empty() => Some(content.clone()),
        _ => None,
    })
}

const BUILD_POSTURES: [(ApprovalMode, &str, &str, &str); 3] = [
    (
        ApprovalMode::Suggest,
        "Ask",
        "Confirm edits and commands as Work runs",
        PANEL_CMD_BUILD_ASK,
    ),
    (
        ApprovalMode::AcceptEdits,
        "Accept Edits",
        "Auto-accept workspace edits, ask before commands",
        PANEL_CMD_BUILD_ACCEPT_EDITS,
    ),
    (
        ApprovalMode::Auto,
        "Auto-Review",
        "Auto-review safe actions against this approved plan",
        PANEL_CMD_BUILD_AUTO,
    ),
];

pub(crate) struct PlanArtifactView {
    pub(crate) session_id: Option<String>,
    pub(crate) plan_path: Option<PathBuf>,
    pub(crate) markdown: String,
    pub(crate) steps: Vec<PlanStep>,
    pub(crate) notes: PlanNotes,
    pub(crate) view_mode: PlanViewMode,
    pub(crate) selected_step: usize,
    pub(crate) raw_scroll: usize,
    pub(crate) annotation_input: Option<String>,
    pub(crate) annotation_cursor: usize,
    pub(crate) build_confirm_open: bool,
    pub(crate) build_posture_index: usize,
    pending_panel_command: Option<String>,
    pub(crate) status_notice: Option<(String, StatusToastLevel)>,
    pub(crate) saved_on_disk: bool,
}

impl PlanArtifactView {
    pub(crate) fn new(
        session_id: Option<String>,
        plan_path: Option<PathBuf>,
        markdown: String,
        notes: PlanNotes,
        saved_on_disk: bool,
        default_posture: ApprovalMode,
    ) -> Self {
        let steps = parse_plan_steps(&markdown);
        let build_posture_index = match default_posture {
            ApprovalMode::AcceptEdits => 1,
            ApprovalMode::Auto => 2,
            _ => 0,
        };
        Self {
            session_id,
            plan_path,
            markdown,
            steps,
            notes,
            view_mode: PlanViewMode::Steps,
            selected_step: 0,
            raw_scroll: 0,
            annotation_input: None,
            annotation_cursor: 0,
            build_confirm_open: false,
            build_posture_index,
            pending_panel_command: None,
            status_notice: None,
            saved_on_disk,
        }
    }

    pub(crate) fn selected_step_line(&self) -> Option<u32> {
        self.steps
            .get(self.selected_step)
            .and_then(|step| u32::try_from(step.line_number).ok())
    }

    pub(crate) fn save_to_disk(&mut self) -> Result<PathBuf, String> {
        let session_id = self
            .session_id
            .as_deref()
            .ok_or_else(|| "No active session id for plan artifact".to_string())?;
        if self.markdown.trim().is_empty() {
            return Err("No plan content to save yet".to_string());
        }
        let path = save_plan_markdown(session_id, &self.markdown)?;
        save_plan_notes(session_id, &self.notes)?;
        self.plan_path = Some(path.clone());
        self.saved_on_disk = true;
        self.status_notice = Some((
            format!("Saved plan to {}", path.display()),
            StatusToastLevel::Success,
        ));
        Ok(path)
    }

    pub(crate) fn reload_from_disk(&mut self, notice: Option<(String, StatusToastLevel)>) {
        if let Some(session_id) = self.session_id.as_deref() {
            match load_plan_markdown(session_id) {
                Ok(Some(markdown)) => {
                    self.markdown = markdown;
                    self.steps = parse_plan_steps(&self.markdown);
                    if !self.steps.is_empty() {
                        self.selected_step = self.selected_step.min(self.steps.len() - 1);
                    } else {
                        self.selected_step = 0;
                    }
                    self.saved_on_disk = true;
                }
                Ok(None) => {}
                Err(error) => {
                    self.status_notice = Some((error, StatusToastLevel::Error));
                    return;
                }
            }
            if let Ok(notes) = load_plan_notes(session_id) {
                self.notes = notes;
            }
            if let Ok(path) = plan_markdown_path(session_id) {
                self.plan_path = Some(path);
            }
        }
        if let Some(notice) = notice {
            self.status_notice = Some(notice);
        }
    }

    fn move_up(&mut self, amount: usize) {
        match self.view_mode {
            PlanViewMode::Steps => {
                self.selected_step = self.selected_step.saturating_sub(amount);
            }
            PlanViewMode::Raw => {
                self.raw_scroll = self.raw_scroll.saturating_sub(amount);
            }
        }
    }

    fn move_down(&mut self, amount: usize) {
        match self.view_mode {
            PlanViewMode::Steps => {
                if !self.steps.is_empty() {
                    self.selected_step =
                        (self.selected_step.saturating_add(amount)).min(self.steps.len() - 1);
                }
            }
            PlanViewMode::Raw => {
                let max_line = self.markdown.lines().count().saturating_sub(1);
                self.raw_scroll = self.raw_scroll.saturating_add(amount).min(max_line);
            }
        }
    }

    fn handle_annotation_key(&mut self, key: KeyEvent) -> ViewAction {
        match key.code {
            KeyCode::Esc => {
                self.annotation_input = None;
                self.annotation_cursor = 0;
                ViewAction::Redraw
            }
            KeyCode::Enter => {
                let text = self.annotation_input.take().unwrap_or_default();
                self.annotation_cursor = 0;
                let trimmed = text.trim();
                if !trimmed.is_empty() && !self.steps.is_empty() {
                    let step_idx = self.selected_step;
                    self.notes.add(step_idx, trimmed.to_string());
                    if let Some(session_id) = self.session_id.as_deref() {
                        match save_plan_notes(session_id, &self.notes) {
                            Ok(_) => {
                                self.status_notice = Some((
                                    format!("Saved note on step {}", step_idx + 1),
                                    StatusToastLevel::Success,
                                ));
                            }
                            Err(err) => {
                                self.status_notice = Some((err, StatusToastLevel::Error));
                            }
                        }
                    } else {
                        self.status_notice = Some((
                            format!("Added note on step {}", step_idx + 1),
                            StatusToastLevel::Info,
                        ));
                    }
                }
                ViewAction::Redraw
            }
            KeyCode::Backspace => {
                if let Some(input) = self.annotation_input.as_mut()
                    && self.annotation_cursor > 0
                {
                    let prev_char = self.annotation_cursor - 1;
                    let start = char_to_byte_index(input, prev_char);
                    let end = char_to_byte_index(input, self.annotation_cursor);
                    input.replace_range(start..end, "");
                    self.annotation_cursor = prev_char;
                }
                ViewAction::Redraw
            }
            KeyCode::Delete => {
                if let Some(input) = self.annotation_input.as_mut() {
                    let len = input.chars().count();
                    if self.annotation_cursor < len {
                        let start = char_to_byte_index(input, self.annotation_cursor);
                        let end = char_to_byte_index(input, self.annotation_cursor + 1);
                        input.replace_range(start..end, "");
                    }
                }
                ViewAction::Redraw
            }
            KeyCode::Left => {
                self.annotation_cursor = self.annotation_cursor.saturating_sub(1);
                ViewAction::Redraw
            }
            KeyCode::Right => {
                if let Some(input) = self.annotation_input.as_ref() {
                    self.annotation_cursor =
                        (self.annotation_cursor + 1).min(input.chars().count());
                }
                ViewAction::Redraw
            }
            KeyCode::Home => {
                self.annotation_cursor = 0;
                ViewAction::Redraw
            }
            KeyCode::End => {
                if let Some(input) = self.annotation_input.as_ref() {
                    self.annotation_cursor = input.chars().count();
                }
                ViewAction::Redraw
            }
            KeyCode::Char(ch)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                if let Some(input) = self.annotation_input.as_mut() {
                    let byte_idx = char_to_byte_index(input, self.annotation_cursor);
                    input.insert(byte_idx, ch);
                    self.annotation_cursor += 1;
                }
                ViewAction::Redraw
            }
            _ => ViewAction::None,
        }
    }

    fn handle_build_confirm_key(&mut self, key: KeyEvent) -> ViewAction {
        match key.code {
            KeyCode::Esc => {
                self.build_confirm_open = false;
                ViewAction::Redraw
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.build_posture_index = self.build_posture_index.saturating_sub(1);
                ViewAction::Redraw
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.build_posture_index =
                    (self.build_posture_index + 1).min(BUILD_POSTURES.len() - 1);
                ViewAction::Redraw
            }
            KeyCode::Char('1') => {
                self.build_posture_index = 0;
                ViewAction::Redraw
            }
            KeyCode::Char('2') => {
                self.build_posture_index = 1;
                ViewAction::Redraw
            }
            KeyCode::Char('3') => {
                self.build_posture_index = 2;
                ViewAction::Redraw
            }
            KeyCode::Enter | KeyCode::Char('b') => {
                if self.markdown.trim().is_empty() {
                    self.build_confirm_open = false;
                    self.status_notice = Some((
                        "No saved plan to build yet".to_string(),
                        StatusToastLevel::Warning,
                    ));
                    return ViewAction::Redraw;
                }
                let _ = self.save_to_disk();
                let command = BUILD_POSTURES[self.build_posture_index].3.to_string();
                ViewAction::EmitAndClose(ViewEvent::ExecutePanelCommand {
                    command,
                    pager_title: None,
                })
            }
            _ => ViewAction::None,
        }
    }
}

impl ModalView for PlanArtifactView {
    fn kind(&self) -> ModalKind {
        ModalKind::PlanArtifact
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn tick(&mut self) -> ViewAction {
        if let Some(command) = self.pending_panel_command.take() {
            return ViewAction::Emit(ViewEvent::ExecutePanelCommand {
                command,
                pager_title: None,
            });
        }
        ViewAction::None
    }

    fn handle_paste(&mut self, text: &str) -> bool {
        let Some(input) = self.annotation_input.as_mut() else {
            return false;
        };
        let sanitized = sanitize_pasted_note(text);
        if sanitized.is_empty() {
            return true;
        }
        let byte_idx = char_to_byte_index(input, self.annotation_cursor);
        input.insert_str(byte_idx, &sanitized);
        self.annotation_cursor += sanitized.chars().count();
        true
    }

    fn handle_key(&mut self, key: KeyEvent) -> ViewAction {
        if self.annotation_input.is_some() {
            return self.handle_annotation_key(key);
        }
        if self.build_confirm_open {
            return self.handle_build_confirm_key(key);
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => ViewAction::Close,
            KeyCode::Tab | KeyCode::Char('m') => {
                self.view_mode = match self.view_mode {
                    PlanViewMode::Steps => PlanViewMode::Raw,
                    PlanViewMode::Raw => PlanViewMode::Steps,
                };
                ViewAction::Redraw
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.move_up(1);
                ViewAction::Redraw
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.move_down(1);
                ViewAction::Redraw
            }
            KeyCode::PageUp => {
                self.move_up(8);
                ViewAction::Redraw
            }
            KeyCode::PageDown => {
                self.move_down(8);
                ViewAction::Redraw
            }
            KeyCode::Home => {
                match self.view_mode {
                    PlanViewMode::Steps => self.selected_step = 0,
                    PlanViewMode::Raw => self.raw_scroll = 0,
                }
                ViewAction::Redraw
            }
            KeyCode::End => {
                match self.view_mode {
                    PlanViewMode::Steps => {
                        self.selected_step = self.steps.len().saturating_sub(1);
                    }
                    PlanViewMode::Raw => {
                        self.raw_scroll = self.markdown.lines().count().saturating_sub(1);
                    }
                }
                ViewAction::Redraw
            }
            KeyCode::Char('a') => {
                if self.steps.is_empty() {
                    self.status_notice = Some((
                        "No steps to annotate yet".to_string(),
                        StatusToastLevel::Warning,
                    ));
                } else {
                    self.view_mode = PlanViewMode::Steps;
                    self.annotation_input = Some(String::new());
                    self.annotation_cursor = 0;
                }
                ViewAction::Redraw
            }
            KeyCode::Char('x') => {
                if !self.steps.is_empty() && self.notes.pop(self.selected_step).is_some() {
                    if let Some(session_id) = self.session_id.as_deref() {
                        match save_plan_notes(session_id, &self.notes) {
                            Ok(_) => {
                                self.status_notice = Some((
                                    format!("Removed last note on step {}", self.selected_step + 1),
                                    StatusToastLevel::Info,
                                ));
                            }
                            Err(err) => {
                                self.status_notice = Some((err, StatusToastLevel::Error));
                            }
                        }
                    }
                }
                ViewAction::Redraw
            }
            KeyCode::Char('s') => {
                if let Err(err) = self.save_to_disk() {
                    self.status_notice = Some((err, StatusToastLevel::Error));
                }
                ViewAction::Redraw
            }
            KeyCode::Char('e') => {
                if self.session_id.is_none() {
                    self.status_notice = Some((
                        "No active session id to edit plan.md".to_string(),
                        StatusToastLevel::Warning,
                    ));
                    return ViewAction::Redraw;
                }
                if !self.markdown.trim().is_empty() {
                    let _ = self.save_to_disk();
                }
                ViewAction::Emit(ViewEvent::ExecutePanelCommand {
                    command: PANEL_CMD_EDIT.to_string(),
                    pager_title: None,
                })
            }
            KeyCode::Char('b') | KeyCode::Enter => {
                if self.markdown.trim().is_empty() {
                    self.status_notice = Some((
                        "No saved plan to build yet".to_string(),
                        StatusToastLevel::Warning,
                    ));
                } else {
                    self.build_confirm_open = true;
                }
                ViewAction::Redraw
            }
            _ => ViewAction::None,
        }
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) -> ViewAction {
        if self.annotation_input.is_some() || self.build_confirm_open {
            return ViewAction::None;
        }
        match mouse.kind {
            MouseEventKind::ScrollUp => {
                self.move_up(1);
                ViewAction::Redraw
            }
            MouseEventKind::ScrollDown => {
                self.move_down(1);
                ViewAction::Redraw
            }
            _ => ViewAction::None,
        }
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        let popup = centered_modal_area(area, 98, 30, 56, 16);
        let right_pill = match self.view_mode {
            PlanViewMode::Steps => format!("Steps ({})", self.steps.len()),
            PlanViewMode::Raw => "Raw Markdown".to_string(),
        };
        let status_badge = if self.saved_on_disk {
            "saved"
        } else {
            "unsaved"
        };
        let frame = SurfaceFrame::new("Plan Artifact")
            .right_pill(
                right_pill,
                Style::default()
                    .fg(palette::WHALE_ACTION)
                    .add_modifier(Modifier::BOLD),
            )
            .bottom_right(status_badge, Style::default().fg(palette::TEXT_MUTED));
        let (inner, _) = render_rounded_modal(area, popup, buf, frame);
        if inner.width < 10 || inner.height < 6 {
            return;
        }

        let footer_hints = if self.annotation_input.is_some() {
            vec![
                ActionHint::new("Enter", "save note"),
                ActionHint::new("Esc", "cancel"),
            ]
        } else if self.build_confirm_open {
            vec![
                ActionHint::new("1/2/3", "posture"),
                ActionHint::new("Enter", "start Work"),
                ActionHint::new("Esc", "back to review"),
            ]
        } else {
            vec![
                ActionHint::new("Tab", "steps/raw"),
                ActionHint::new("a", "annotate"),
                ActionHint::new("s", "save"),
                ActionHint::new("e", "$EDITOR"),
                ActionHint::new("b/Enter", "build plan"),
                ActionHint::new("Esc", "close"),
            ]
        };
        let footer = action_footer_lines(&footer_hints, inner.width);
        let footer_height = u16::try_from(footer.len()).unwrap_or(1).max(1);
        let notice_height = u16::from(self.status_notice.is_some());
        let overlay_height = if self.annotation_input.is_some() {
            3
        } else if self.build_confirm_open {
            6
        } else {
            0
        };

        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Min(3),
                Constraint::Length(overlay_height),
                Constraint::Length(notice_height),
                Constraint::Length(footer_height),
            ])
            .split(inner);

        let path_label = self
            .plan_path
            .as_ref()
            .map(|p| p.display().to_string())
            .or_else(|| self.session_id.clone())
            .unwrap_or_else(|| "no active session".to_string());
        let note_count = self.notes.total_count();
        let header_line = Line::from(vec![
            Span::styled("Session plan: ", Style::default().fg(palette::TEXT_MUTED)),
            Span::styled(path_label, Style::default().fg(palette::TEXT_PRIMARY)),
            Span::styled(
                format!("  ({} steps, {} notes)", self.steps.len(), note_count),
                Style::default().fg(palette::TEXT_DIM),
            ),
        ]);
        Paragraph::new(header_line).render(chunks[0], buf);
        render_modal_rule(chunks[1], buf);

        let body = chunks[2];
        if self.markdown.trim().is_empty() {
            let empty_lines = vec![
                Line::from(Span::styled(
                    "No saved plan for this session yet.",
                    Style::default()
                        .fg(palette::TEXT_PRIMARY)
                        .add_modifier(Modifier::BOLD),
                )),
                Line::from(Span::styled(
                    "Switch to Plan mode (/mode plan) to draft a plan, or press e to author plan.md in $EDITOR.",
                    Style::default().fg(palette::TEXT_MUTED),
                )),
            ];
            Paragraph::new(empty_lines)
                .wrap(Wrap { trim: false })
                .render(body, buf);
        } else {
            match self.view_mode {
                PlanViewMode::Steps => self.render_steps_body(body, buf),
                PlanViewMode::Raw => self.render_raw_body(body, buf),
            }
        }

        if let Some(input) = self.annotation_input.as_ref() {
            let box_area = chunks[3];
            render_modal_rule(
                Rect {
                    height: 1,
                    ..box_area
                },
                buf,
            );
            let prompt_area = Rect {
                y: box_area.y.saturating_add(1),
                height: box_area.height.saturating_sub(1),
                ..box_area
            };
            let byte_idx = char_to_byte_index(input, self.annotation_cursor);
            let before = &input[..byte_idx];
            let after = &input[byte_idx..];
            let lines = vec![
                Line::from(Span::styled(
                    format!("Add note for Step {}:", self.selected_step + 1),
                    Style::default()
                        .fg(palette::WHALE_ACTION)
                        .add_modifier(Modifier::BOLD),
                )),
                Line::from(vec![
                    Span::styled("> ", Style::default().fg(palette::WHALE_ACTION)),
                    Span::styled(
                        before.to_string(),
                        Style::default().fg(palette::TEXT_PRIMARY),
                    ),
                    Span::styled(
                        "|",
                        Style::default()
                            .fg(palette::WHALE_ACTION)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        after.to_string(),
                        Style::default().fg(palette::TEXT_PRIMARY),
                    ),
                ]),
            ];
            Paragraph::new(lines).render(prompt_area, buf);
        } else if self.build_confirm_open {
            let box_area = chunks[3];
            render_modal_rule(
                Rect {
                    height: 1,
                    ..box_area
                },
                buf,
            );
            let confirm_area = Rect {
                y: box_area.y.saturating_add(1),
                height: box_area.height.saturating_sub(1),
                ..box_area
            };
            let mut lines = vec![Line::from(Span::styled(
                "Approve and build this plan in Work mode (choose permission posture):",
                Style::default()
                    .fg(palette::WHALE_ACTION)
                    .add_modifier(Modifier::BOLD),
            ))];
            for (idx, (_, label, desc, _)) in BUILD_POSTURES.iter().enumerate() {
                let selected = idx == self.build_posture_index;
                let marker = if selected { "▸ " } else { "  " };
                let style = if selected {
                    Style::default()
                        .fg(palette::TEXT_PRIMARY)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(palette::TEXT_MUTED)
                };
                lines.push(Line::from(vec![
                    Span::styled(format!("{marker}{}. {label}", idx + 1), style),
                    Span::styled(format!(" — {desc}"), Style::default().fg(palette::TEXT_DIM)),
                ]));
            }
            Paragraph::new(lines).render(confirm_area, buf);
        }

        if let Some((notice, level)) = self.status_notice.as_ref() {
            let color = match level {
                StatusToastLevel::Success => palette::STATUS_SUCCESS,
                StatusToastLevel::Warning => palette::STATUS_WARNING,
                StatusToastLevel::Error => palette::STATUS_ERROR,
                StatusToastLevel::Info => palette::WHALE_ACTION,
            };
            Paragraph::new(Line::from(Span::styled(
                notice.clone(),
                Style::default().fg(color),
            )))
            .render(chunks[4], buf);
        }

        Paragraph::new(footer).render(chunks[5], buf);
    }
}

impl PlanArtifactView {
    fn render_steps_body(&self, body: Rect, buf: &mut Buffer) {
        let notes_for_selected = self.notes.for_step(self.selected_step);
        let detail_height = if notes_for_selected.is_empty() {
            2
        } else {
            (notes_for_selected.len() + 2).min(6) as u16
        };
        let split = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(3), Constraint::Length(detail_height)])
            .split(body);

        let visible_rows = usize::from(split[0].height).max(1);
        let offset = self
            .selected_step
            .saturating_sub(visible_rows.saturating_sub(1));
        let content_area =
            render_panel_scroll_rail(split[0], buf, self.steps.len(), offset, visible_rows, true);

        let mut list_lines = Vec::new();
        for step in self.steps.iter().skip(offset).take(visible_rows) {
            let selected = step.index == self.selected_step;
            let marker = if selected { "▸ " } else { "  " };
            let badge = match step.checked {
                Some(true) => "[x] ",
                Some(false) => "[ ] ",
                None => "",
            };
            let note_count = self.notes.for_step(step.index).len();
            let note_tag = if note_count == 1 {
                " [1 note]".to_string()
            } else if note_count > 1 {
                format!(" [{note_count} notes]")
            } else {
                String::new()
            };
            let title_style = if selected {
                Style::default()
                    .fg(palette::TEXT_PRIMARY)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(palette::TEXT_MUTED)
            };
            list_lines.push(Line::from(vec![
                Span::styled(
                    format!("{marker}{}. {badge}", step.number),
                    if selected {
                        Style::default()
                            .fg(palette::WHALE_ACTION)
                            .add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(palette::TEXT_DIM)
                    },
                ),
                Span::styled(step.title.clone(), title_style),
                Span::styled(note_tag, Style::default().fg(palette::STATUS_WARNING)),
            ]));
        }
        Paragraph::new(list_lines).render(content_area, buf);

        let detail_area = split[1];
        render_modal_rule(
            Rect {
                height: 1,
                ..detail_area
            },
            buf,
        );
        let notes_rect = Rect {
            y: detail_area.y.saturating_add(1),
            height: detail_area.height.saturating_sub(1),
            ..detail_area
        };
        let mut detail_lines = Vec::new();
        if notes_for_selected.is_empty() {
            detail_lines.push(Line::from(Span::styled(
                "No notes on this step. Press a to add an inline review note.",
                Style::default().fg(palette::TEXT_DIM),
            )));
        } else {
            for (idx, note) in notes_for_selected.iter().enumerate() {
                detail_lines.push(Line::from(vec![
                    Span::styled(
                        format!("Note {}: ", idx + 1),
                        Style::default()
                            .fg(palette::STATUS_WARNING)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(note.clone(), Style::default().fg(palette::TEXT_PRIMARY)),
                ]));
            }
        }
        Paragraph::new(detail_lines)
            .wrap(Wrap { trim: false })
            .render(notes_rect, buf);
    }

    fn render_raw_body(&self, body: Rect, buf: &mut Buffer) {
        let lines: Vec<Line<'static>> = self
            .markdown
            .lines()
            .enumerate()
            .map(|(idx, line)| {
                Line::from(vec![
                    Span::styled(
                        format!("{:>3} ", idx + 1),
                        Style::default().fg(palette::TEXT_DIM),
                    ),
                    Span::styled(line.to_string(), Style::default().fg(palette::TEXT_PRIMARY)),
                ])
            })
            .collect();
        let total = lines.len();
        let visible = usize::from(body.height).max(1);
        let content_area =
            render_panel_scroll_rail(body, buf, total, self.raw_scroll, visible, true);
        let _ = render_wrapped_detail(lines, content_area, buf, self.raw_scroll);
    }
}

pub(crate) fn open_from_app(app: &mut App, arg: Option<&str>) {
    let subcommand = arg
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);
    let session_id = app.current_session_id.clone();

    let (disk_markdown, disk_notes, plan_path, mut saved_on_disk) =
        if let Some(sid) = session_id.as_deref() {
            let md = load_plan_markdown(sid).ok().flatten();
            let notes = load_plan_notes(sid).unwrap_or_default();
            let path = plan_markdown_path(sid).ok();
            let on_disk = md.is_some();
            (md, notes, path, on_disk)
        } else {
            (None, PlanNotes::default(), None, false)
        };

    let markdown = disk_markdown
        .or_else(|| latest_plan_candidate_from_app(app))
        .unwrap_or_default();

    let mut notice = None;
    if !saved_on_disk
        && !markdown.trim().is_empty()
        && let Some(sid) = session_id.as_deref()
        && save_plan_markdown(sid, &markdown).is_ok()
    {
        saved_on_disk = true;
    }

    if subcommand.as_deref() == Some("save") {
        match session_id.as_deref() {
            Some(sid) if !markdown.trim().is_empty() => match save_plan_markdown(sid, &markdown) {
                Ok(path) => {
                    let _ = save_plan_notes(sid, &disk_notes);
                    saved_on_disk = true;
                    let msg = format!("Saved session plan to {}", path.display());
                    app.push_status_toast(msg.clone(), StatusToastLevel::Success, Some(6_000));
                    notice = Some((msg, StatusToastLevel::Success));
                }
                Err(err) => {
                    app.push_status_toast(err.clone(), StatusToastLevel::Error, Some(8_000));
                    notice = Some((err, StatusToastLevel::Error));
                }
            },
            Some(_) => {
                let msg = "No plan output to save yet.".to_string();
                app.push_status_toast(msg.clone(), StatusToastLevel::Warning, Some(6_000));
                notice = Some((msg, StatusToastLevel::Warning));
            }
            None => {
                let msg = "No active session to save a plan for.".to_string();
                app.push_status_toast(msg.clone(), StatusToastLevel::Warning, Some(6_000));
                notice = Some((msg, StatusToastLevel::Warning));
            }
        }
    }

    let mut view = PlanArtifactView::new(
        session_id,
        plan_path,
        markdown,
        disk_notes,
        saved_on_disk,
        app.agent_approval_baseline(),
    );
    view.status_notice = notice;

    match subcommand.as_deref() {
        Some("edit") => {
            view.pending_panel_command = Some(PANEL_CMD_EDIT.to_string());
        }
        Some("build") => {
            if view.markdown.trim().is_empty() {
                view.status_notice = Some((
                    "No saved plan to build yet".to_string(),
                    StatusToastLevel::Warning,
                ));
            } else if should_never_auto_skip_plan_review(app.mode, app.agent_approval_baseline()) {
                view.build_confirm_open = true;
            }
        }
        _ => {}
    }

    if app.view_stack.top_kind() == Some(ModalKind::PlanArtifact) {
        let _ = app.view_stack.pop();
    }
    app.view_stack.push(view);
    app.needs_redraw = true;
}

pub(crate) async fn handle_panel_command(
    terminal: &mut Terminal<ColorCompatBackend<Stdout>>,
    app: &mut App,
    config: &mut Config,
    engine_handle: &mut EngineHandle,
    command: &str,
) -> Result<()> {
    match command {
        PANEL_CMD_EDIT => {
            let Some(session_id) = app.current_session_id.clone() else {
                app.push_status_toast(
                    "No active session for plan.md".to_string(),
                    StatusToastLevel::Warning,
                    Some(6_000),
                );
                return Ok(());
            };
            let path = match plan_markdown_path(&session_id) {
                Ok(path) => path,
                Err(err) => {
                    app.push_status_toast(err, StatusToastLevel::Error, Some(8_000));
                    return Ok(());
                }
            };
            let selected_line = if app.view_stack.top_kind() == Some(ModalKind::PlanArtifact) {
                let mut popped = app.view_stack.pop();
                let line = popped
                    .as_mut()
                    .and_then(|view| view.as_any_mut().downcast_mut::<PlanArtifactView>())
                    .and_then(|view| view.selected_step_line());
                if let Some(view) = popped {
                    app.view_stack.push_boxed(view);
                }
                line
            } else {
                None
            };
            if !path.exists() {
                let seed = latest_plan_candidate_from_app(app).unwrap_or_default();
                if let Err(err) = save_plan_markdown(&session_id, &seed) {
                    app.push_status_toast(err, StatusToastLevel::Error, Some(8_000));
                    return Ok(());
                }
            }
            let outcome = spawn_editor_for_path(
                terminal,
                app.use_alt_screen(),
                app.use_mouse_capture,
                app.use_bracketed_paste,
                &path,
                selected_line,
            );
            let notice = match outcome {
                Ok(EditorOutcome::Edited(_)) => (
                    format!("Reloaded edited {}", path.display()),
                    StatusToastLevel::Success,
                ),
                Ok(EditorOutcome::Unchanged) => {
                    ("No changes in plan.md".to_string(), StatusToastLevel::Info)
                }
                Ok(EditorOutcome::Cancelled) => (
                    "Editor cancelled; plan.md unchanged".to_string(),
                    StatusToastLevel::Warning,
                ),
                Err(err) => (
                    format!("Failed to launch $EDITOR: {err}"),
                    StatusToastLevel::Error,
                ),
            };
            if app.view_stack.top_kind() == Some(ModalKind::PlanArtifact)
                && let Some(mut boxed) = app.view_stack.pop()
            {
                if let Some(view) = boxed.as_any_mut().downcast_mut::<PlanArtifactView>() {
                    view.reload_from_disk(Some(notice.clone()));
                }
                app.view_stack.push_boxed(boxed);
            }
            app.push_status_toast(notice.0, notice.1, Some(6_000));
            app.needs_redraw = true;
            Ok(())
        }
        PANEL_CMD_BUILD_ASK | PANEL_CMD_BUILD_ACCEPT_EDITS | PANEL_CMD_BUILD_AUTO => {
            let posture = match command {
                PANEL_CMD_BUILD_ASK => ApprovalMode::Suggest,
                PANEL_CMD_BUILD_ACCEPT_EDITS => ApprovalMode::AcceptEdits,
                PANEL_CMD_BUILD_AUTO => ApprovalMode::Auto,
                _ => ApprovalMode::Suggest,
            };
            let (markdown, notes) = if let Some(sid) = app.current_session_id.as_deref() {
                let md = load_plan_markdown(sid)
                    .ok()
                    .flatten()
                    .or_else(|| latest_plan_candidate_from_app(app))
                    .unwrap_or_default();
                let notes = load_plan_notes(sid).unwrap_or_default();
                (md, notes)
            } else {
                (
                    latest_plan_candidate_from_app(app).unwrap_or_default(),
                    PlanNotes::default(),
                )
            };
            if markdown.trim().is_empty() {
                app.push_status_toast(
                    "No saved plan to build".to_string(),
                    StatusToastLevel::Warning,
                    Some(6_000),
                );
                return Ok(());
            }
            let steps = parse_plan_steps(&markdown);
            let combined = compose_execution_plan(&markdown, &steps, &notes);
            super::ui::build_saved_plan_in_work_mode(app, config, engine_handle, posture, combined)
                .await
        }
        _ => Ok(()),
    }
}

pub(crate) fn should_never_auto_skip_plan_review(
    _mode: AppMode,
    _work_posture: ApprovalMode,
) -> bool {
    true
}
