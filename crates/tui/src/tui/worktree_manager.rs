//! Native worktree manager UI (list / create / switch / compare).
//!
//! Data lives in [`codewhale_engine::git_status`]; this module is pure presentation +
//! key handling. Never blocks the render path on git subprocesses — refresh
//! is scheduled via `git_status::refresh_if_stale` / `force_refresh` from
//! background-friendly call sites.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::tui::views::{ModalKind, ModalView, ViewAction, ViewEvent};
use codewhale_engine::git_status::{self, GitStatusSnapshot, WorktreeEntry};
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_palette as palette;
use codewhale_tui_kit::menu_style;
use codewhale_tui_kit::ui_text::truncate_line_to_width;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph, Widget},
};

/// Modes inside the worktree manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    List,
    Create,
    Compare,
}

struct PendingWorktreeCreate {
    cell: Arc<Mutex<Option<WorktreeCreateOutcome>>>,
}

enum WorktreeCreateOutcome {
    Created {
        path: PathBuf,
        snapshot: GitStatusSnapshot,
    },
    Failed(String),
}

/// Native worktree manager modal.
pub struct WorktreeManagerView {
    workspace: PathBuf,
    selected: usize,
    mode: Mode,
    create_buffer: String,
    create_as_new_branch: bool,
    compare_against: Option<PathBuf>,
    status: Option<String>,
    last_snapshot: GitStatusSnapshot,
    current_flags: Vec<bool>,
    pending_create: Option<PendingWorktreeCreate>,
    locale: Locale,
}

impl WorktreeManagerView {
    #[must_use]
    pub fn new(workspace: impl Into<PathBuf>) -> Self {
        let workspace = workspace.into();
        git_status::refresh_if_stale(&workspace);
        let last_snapshot = git_status::cached_status();
        let mut view = Self {
            workspace,
            selected: 0,
            mode: Mode::List,
            create_buffer: String::new(),
            create_as_new_branch: true,
            compare_against: None,
            status: None,
            last_snapshot,
            current_flags: Vec::new(),
            pending_create: None,
            locale: Locale::En,
        };
        view.recompute_current_flags();
        view
    }

    fn refresh(&mut self) {
        let snapshot = git_status::force_refresh(&self.workspace);
        self.adopt_snapshot(snapshot);
    }

    fn adopt_snapshot(&mut self, snapshot: GitStatusSnapshot) {
        self.last_snapshot = snapshot;
        let n = self.last_snapshot.worktrees.len().max(1);
        if self.selected >= n {
            self.selected = n.saturating_sub(1);
        }
        self.recompute_current_flags();
    }

    fn recompute_current_flags(&mut self) {
        self.current_flags = self
            .last_snapshot
            .worktrees
            .iter()
            .map(|entry| same_path(&self.workspace, &entry.path))
            .collect();
    }

    fn entries(&self) -> &[WorktreeEntry] {
        &self.last_snapshot.worktrees
    }

    fn selected_entry(&self) -> Option<&WorktreeEntry> {
        self.entries().get(self.selected)
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    let a = a.canonicalize().unwrap_or_else(|_| a.to_path_buf());
    let b = b.canonicalize().unwrap_or_else(|_| b.to_path_buf());
    a == b
}

fn worktree_name_error(name: &str) -> Option<MessageId> {
    if name.is_empty() {
        Some(MessageId::WorktreeNameEmpty)
    } else if name.starts_with('-') {
        Some(MessageId::WorktreeNameLeadingDash)
    } else if name.contains("..") {
        Some(MessageId::WorktreeNameDotDot)
    } else if name.contains('\\') {
        Some(MessageId::WorktreeNameBackslash)
    } else if name.chars().any(char::is_control) {
        Some(MessageId::WorktreeNameControlChars)
    } else {
        None
    }
}

impl ModalView for WorktreeManagerView {
    fn kind(&self) -> ModalKind {
        ModalKind::WorktreeManager
    }

    fn set_locale(&mut self, locale: Locale) {
        self.locale = locale;
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn handle_key(&mut self, key: KeyEvent) -> ViewAction {
        match self.mode {
            Mode::List => self.handle_list_key(key),
            Mode::Create => self.handle_create_key(key),
            Mode::Compare => self.handle_compare_key(key),
        }
    }

    fn handle_paste(&mut self, text: &str) -> bool {
        if self.mode != Mode::Create {
            return false;
        }
        let sanitized = text
            .trim_end_matches(['\r', '\n'])
            .replace("\r\n", "\n")
            .replace(char::is_control, " ");
        if !sanitized.is_empty() {
            self.create_buffer.push_str(&sanitized);
        }
        true
    }

    fn tick(&mut self) -> ViewAction {
        let landed = self
            .pending_create
            .as_ref()
            .and_then(|pending| pending.cell.lock().ok().and_then(|mut guard| guard.take()));
        let Some(outcome) = landed else {
            return ViewAction::None;
        };
        self.pending_create = None;
        match outcome {
            WorktreeCreateOutcome::Created { path, snapshot } => {
                self.adopt_snapshot(snapshot);
                self.mode = Mode::List;
                self.status = Some(format!("Created worktree at {}", path.display()));
            }
            WorktreeCreateOutcome::Failed(err) => {
                self.status = Some(format!("Create failed: {err}"));
            }
        }
        ViewAction::Redraw
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        let popup = centered(area, 72, 18.min(area.height.saturating_sub(2)));
        Clear.render(popup, buf);
        Block::default()
            .borders(Borders::ALL)
            .title(" Worktrees ")
            .border_style(Style::default().fg(palette::BORDER_COLOR))
            .style(
                Style::default()
                    .fg(palette::TEXT_PRIMARY)
                    .bg(palette::SURFACE_ELEVATED),
            )
            .render(popup, buf);

        let inner = Rect {
            x: popup.x.saturating_add(1),
            y: popup.y.saturating_add(1),
            width: popup.width.saturating_sub(2),
            height: popup.height.saturating_sub(2),
        };
        if inner.width == 0 || inner.height == 0 {
            return;
        }

        match self.mode {
            Mode::List => self.render_list(inner, buf),
            Mode::Create => self.render_create(inner, buf),
            Mode::Compare => self.render_compare(inner, buf),
        }
    }
}

impl WorktreeManagerView {
    fn handle_list_key(&mut self, key: KeyEvent) -> ViewAction {
        match key.code {
            KeyCode::Esc => ViewAction::Close,
            KeyCode::Up | KeyCode::Char('k') => {
                self.selected = self.selected.saturating_sub(1);
                ViewAction::None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                let max = self.entries().len().saturating_sub(1);
                self.selected = (self.selected + 1).min(max);
                ViewAction::None
            }
            KeyCode::Char('r')
                if key.modifiers.contains(KeyModifiers::CONTROL)
                    || key.modifiers == KeyModifiers::NONE =>
            {
                self.refresh();
                self.status = Some("Refreshed worktree list".into());
                ViewAction::None
            }
            KeyCode::Char('n') => {
                self.mode = Mode::Create;
                self.create_buffer.clear();
                ViewAction::None
            }
            KeyCode::Char('d') => {
                if let Some(path) = self.selected_entry().map(|e| e.path.clone()) {
                    let name = path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("worktree")
                        .to_string();
                    self.compare_against = Some(path);
                    self.mode = Mode::Compare;
                    self.status = Some(format!("Diff against {name}"));
                }
                ViewAction::None
            }
            KeyCode::Enter => {
                if let Some(entry) = self.selected_entry() {
                    let path = entry.path.display().to_string();
                    let current = self
                        .current_flags
                        .get(self.selected)
                        .copied()
                        .unwrap_or(false);
                    if current {
                        self.status = Some("Already in this worktree".into());
                        ViewAction::None
                    } else {
                        ViewAction::Emit(ViewEvent::StatusToast {
                            level: crate::tui::app::StatusToastLevel::Info,
                            message: format!(
                                "Switch: open a new session in {path} (cwd switch is session-scoped)"
                            ),
                        })
                    }
                } else {
                    ViewAction::None
                }
            }
            _ => ViewAction::None,
        }
    }

    fn handle_create_key(&mut self, key: KeyEvent) -> ViewAction {
        match key.code {
            KeyCode::Esc => {
                self.mode = Mode::List;
                ViewAction::None
            }
            KeyCode::Backspace => {
                self.create_buffer.pop();
                ViewAction::None
            }
            KeyCode::Char('b') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.create_as_new_branch = !self.create_as_new_branch;
                ViewAction::None
            }
            KeyCode::Enter => {
                if self.pending_create.is_some() {
                    return ViewAction::None;
                }
                let name = self.create_buffer.trim();
                if let Some(message) = worktree_name_error(name) {
                    self.status = Some(tr(self.locale, message).into_owned());
                    return ViewAction::None;
                }
                let path = self
                    .workspace
                    .join(".cw-worktrees")
                    .join(name.replace('/', "-"));
                let repo = self
                    .last_snapshot
                    .root
                    .clone()
                    .unwrap_or_else(|| self.workspace.clone());
                let branch = name.to_string();
                let new_branch = self.create_as_new_branch;
                let workspace = self.workspace.clone();
                let cell = Arc::new(Mutex::new(None));
                let slot = Arc::clone(&cell);
                codewhale_util::utils::spawn_blocking_supervised("worktree-create", move || {
                    let outcome =
                        match git_status::create_worktree(&repo, &path, &branch, new_branch) {
                            Ok(()) => WorktreeCreateOutcome::Created {
                                snapshot: git_status::force_refresh(&workspace),
                                path,
                            },
                            Err(err) => WorktreeCreateOutcome::Failed(err),
                        };
                    if let Ok(mut guard) = slot.lock() {
                        *guard = Some(outcome);
                    }
                });
                self.pending_create = Some(PendingWorktreeCreate { cell });
                ViewAction::None
            }
            KeyCode::Char(c)
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                self.create_buffer.push(c);
                ViewAction::None
            }
            _ => ViewAction::None,
        }
    }

    fn handle_compare_key(&mut self, key: KeyEvent) -> ViewAction {
        match key.code {
            KeyCode::Esc => {
                self.mode = Mode::List;
                self.compare_against = None;
                ViewAction::None
            }
            KeyCode::Enter => {
                let Some(path) = self.compare_against.clone() else {
                    return ViewAction::None;
                };
                // Emit a status that dogfood can follow; full diff_render
                // integration uses existing /diff tooling against the path.
                ViewAction::Emit(ViewEvent::StatusToast {
                    level: crate::tui::app::StatusToastLevel::Info,
                    message: format!(
                        "Diff against {}: use /diff or context-menu Diff on a file",
                        path.display()
                    ),
                })
            }
            _ => ViewAction::None,
        }
    }

    fn render_list(&self, area: Rect, buf: &mut Buffer) {
        let mut lines: Vec<Line<'static>> = Vec::new();
        let branch = self.last_snapshot.branch.as_deref().unwrap_or("detached");
        lines.push(Line::from(vec![
            Span::styled("repo ", Style::default().fg(palette::TEXT_MUTED)),
            Span::styled(
                branch.to_string(),
                Style::default()
                    .fg(palette::WHALE_ACTION)
                    .add_modifier(Modifier::BOLD),
            ),
            if self.last_snapshot.dirty {
                Span::styled(" *", Style::default().fg(palette::STATUS_WARNING))
            } else {
                Span::raw("")
            },
        ]));
        lines.push(Line::from(Span::styled(
            "n new · d diff against · Enter switch · r refresh · Esc close",
            Style::default().fg(palette::TEXT_HINT),
        )));
        lines.push(Line::from(""));

        if self.entries().is_empty() {
            lines.push(Line::from(Span::styled(
                tr(self.locale, MessageId::WorktreeNoneListed),
                Style::default().fg(palette::TEXT_MUTED),
            )));
        } else {
            for (i, entry) in self.entries().iter().enumerate() {
                let selected = i == self.selected;
                let current = self.current_flags.get(i).copied().unwrap_or(false);
                let marker = if selected { "▸ " } else { "  " };
                let cur = if current { " · current" } else { "" };
                let locked = if entry.locked { " 🔒" } else { "" };
                let branch = entry.branch.as_deref().unwrap_or("detached");
                let path = entry
                    .path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or_else(|| entry.path.to_str().unwrap_or("?"));
                let text = format!("{marker}{path} · {branch}{cur}{locked}");
                let style = if selected {
                    menu_style::selected_row_style_with_fg(palette::WHALE_ACTION)
                } else if current {
                    Style::default().fg(palette::WHALE_LIVE)
                } else {
                    Style::default().fg(palette::TEXT_PRIMARY)
                };
                // One-cell accent rail on selected row.
                let rail = if selected { "▌" } else { " " };
                lines.push(Line::from(vec![
                    Span::styled(rail, Style::default().fg(palette::WHALE_ACTION)),
                    Span::styled(
                        truncate_line_to_width(&text, usize::from(area.width.saturating_sub(2))),
                        style,
                    ),
                ]));
            }
        }

        if let Some(status) = &self.status {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                status.clone(),
                Style::default().fg(palette::TEXT_MUTED),
            )));
        }

        Paragraph::new(lines).render(area, buf);
    }

    fn render_create(&self, area: Rect, buf: &mut Buffer) {
        let kind = if self.create_as_new_branch {
            "new branch"
        } else {
            "existing branch"
        };
        let lines = vec![
            Line::from(Span::styled(
                "Create worktree",
                Style::default()
                    .fg(palette::TEXT_PRIMARY)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(Span::styled(
                format!("Ctrl+B toggle · currently: {kind}"),
                Style::default().fg(palette::TEXT_HINT),
            )),
            Line::from(""),
            Line::from(vec![
                Span::styled("name › ", Style::default().fg(palette::TEXT_MUTED)),
                Span::styled(
                    self.create_buffer.clone(),
                    Style::default().fg(palette::WHALE_ACTION),
                ),
                Span::styled("█", Style::default().fg(palette::TEXT_HINT)),
            ]),
            Line::from(""),
            Line::from(Span::styled(
                tr(self.locale, MessageId::WorktreeCreateFooter),
                Style::default().fg(palette::TEXT_HINT),
            )),
            if let Some(status) = &self.status {
                Line::from(Span::styled(
                    status.clone(),
                    Style::default().fg(palette::STATUS_WARNING),
                ))
            } else {
                Line::from("")
            },
        ];
        Paragraph::new(lines).render(area, buf);
    }

    fn render_compare(&self, area: Rect, buf: &mut Buffer) {
        let path = self
            .compare_against
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "(none)".into());
        let lines = vec![
            Line::from(Span::styled(
                "Diff against worktree",
                Style::default()
                    .fg(palette::TEXT_PRIMARY)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
            Line::from(Span::styled(
                truncate_line_to_width(&path, usize::from(area.width)),
                Style::default().fg(palette::WHALE_LIVE),
            )),
            Line::from(""),
            Line::from(Span::styled(
                "Enter: show diff workflow · Esc back",
                Style::default().fg(palette::TEXT_HINT),
            )),
            Line::from(Span::styled(
                "Uses existing diff_render surfaces — never blocks UI on git.",
                Style::default().fg(palette::TEXT_MUTED),
            )),
        ];
        Paragraph::new(lines).render(area, buf);
    }
}

fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect {
        x: area.x.saturating_add(area.width.saturating_sub(width) / 2),
        y: area
            .y
            .saturating_add(area.height.saturating_sub(height) / 2),
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manager_constructs_from_workspace() {
        let view = WorktreeManagerView::new(std::env::temp_dir());
        assert_eq!(view.mode, Mode::List);
    }

    #[test]
    fn truncation_keeps_whole_emoji_and_cjk_clusters_within_width() {
        let family = "👨‍👩‍👧‍👦".repeat(8);
        let clipped = truncate_line_to_width(&family, 10);
        assert!(unicode_width::UnicodeWidthStr::width(clipped.as_str()) <= 10);
        assert!(clipped.ends_with("..."));
        assert!(
            clipped
                .trim_end_matches("...")
                .chars()
                .count()
                .is_multiple_of(7)
        );
        let cjk = truncate_line_to_width("工作树工作树工作树", 7);
        assert!(unicode_width::UnicodeWidthStr::width(cjk.as_str()) <= 7);
        assert!(cjk.ends_with("..."));
    }

    #[test]
    fn create_mode_accepts_sanitized_paste_and_list_ignores_paste() {
        let mut view = WorktreeManagerView::new(std::env::temp_dir());
        assert!(!view.handle_paste("feat/demo\r\n"));
        assert!(view.create_buffer.is_empty());

        view.handle_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE));
        assert_eq!(view.mode, Mode::Create);
        assert!(view.handle_paste("feat/demo\t1\r\n"));
        assert_eq!(view.create_buffer, "feat/demo 1");
        assert!(view.handle_paste("\r\n"));
        assert_eq!(view.create_buffer, "feat/demo 1");
    }
}
