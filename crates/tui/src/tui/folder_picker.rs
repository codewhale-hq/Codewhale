use std::cell::{Cell, RefCell};
use std::path::{Component, MAIN_SEPARATOR, Path, PathBuf};
use std::sync::{Arc, Mutex};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::Style,
    text::{Line, Span},
    widgets::{Paragraph, Widget},
};
use unicode_width::UnicodeWidthStr;

use crate::tui::app::App;
use crate::tui::views::rounded::{
    pad_selected_line, render_rounded_footer, render_rounded_surface,
};
use crate::tui::views::{
    ActionHint, CommandPaletteAction, ModalKind, ModalView, ViewAction, ViewEvent,
    render_panel_scroll_rail,
};
use crate::tui::workspace_context::truncate_left;
use crate::tui::worktree_setup_review::wrap_rows;
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_palette as palette;
use codewhale_tui_kit::list_nav::{self, Motion};
use codewhale_tui_kit::menu_style;
use codewhale_util::utils::display_path_with_home;

const MAX_RECENT: usize = 6;
const MAX_CHILDREN: usize = 2_000;
const NOTE_MIN_HEIGHT: u16 = 9;
const ENTER_ZONE: u16 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowKind {
    Recent,
    Here,
    Parent,
    Child,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    kind: RowKind,
    path: PathBuf,
}

enum Visual {
    Heading(String),
    Row(usize),
}

enum Loaded {
    Recent(Vec<PathBuf>),
    Folder {
        dir: PathBuf,
        children: Option<Vec<PathBuf>>,
    },
}

#[derive(Clone, Copy)]
struct RowHit {
    area: Rect,
    row: usize,
    enters: bool,
}

pub(crate) struct FolderPickerView {
    locale: Locale,
    home: Option<PathBuf>,
    current: PathBuf,
    has_conversation: bool,
    browse: PathBuf,
    query: String,
    recent: Vec<PathBuf>,
    listed: Option<PathBuf>,
    children: Vec<PathBuf>,
    unreadable: bool,
    rows: Vec<Row>,
    selected: usize,
    return_to: Option<PathBuf>,
    inbox: Arc<Mutex<Vec<Loaded>>>,
    scroll: Cell<usize>,
    page: Cell<usize>,
    hits: RefCell<Vec<RowHit>>,
    trust: RefCell<Option<(PathBuf, bool)>>,
}

pub(crate) fn open_from_app(app: &mut App) {
    if app.view_stack.top_kind() == Some(ModalKind::FolderPicker) {
        return;
    }
    let view = FolderPickerView::new(
        app.workspace.clone(),
        codewhale_paths::user_home(),
        !app.api_messages.is_empty(),
        app.ui_locale,
    );
    app.view_stack.push(view);
    app.needs_redraw = true;
}

impl FolderPickerView {
    fn new(
        current: PathBuf,
        home: Option<PathBuf>,
        has_conversation: bool,
        locale: Locale,
    ) -> Self {
        let mut view = Self {
            locale,
            home,
            browse: current.clone(),
            has_conversation,
            query: String::new(),
            recent: Vec::new(),
            listed: None,
            children: Vec::new(),
            unreadable: false,
            rows: Vec::new(),
            selected: 0,
            return_to: None,
            inbox: Arc::default(),
            scroll: Cell::new(0),
            page: Cell::new(1),
            hits: RefCell::default(),
            trust: RefCell::default(),
            current,
        };
        let current = view.current.clone();
        view.load("folder-recent", move || {
            Loaded::Recent(recent_folders(&current))
        });
        view.refresh();
        view
    }

    fn load(&mut self, name: &'static str, work: impl FnOnce() -> Loaded + Send + 'static) {
        if tokio::runtime::Handle::try_current().is_ok() {
            let inbox = Arc::clone(&self.inbox);
            let spawned = std::thread::Builder::new()
                .name(name.to_string())
                .spawn(move || {
                    let loaded = work();
                    if let Ok(mut inbox) = inbox.lock() {
                        inbox.push(loaded);
                    }
                });
            if let Err(error) = spawned {
                tracing::warn!(%error, "folder listing did not start");
            }
        } else {
            self.install(work());
        }
    }

    fn install(&mut self, loaded: Loaded) {
        match loaded {
            Loaded::Recent(recent) => self.recent = recent,
            Loaded::Folder { dir, children } => {
                if self.listed.as_deref() != Some(dir.as_path()) {
                    return;
                }
                self.unreadable = children.is_none();
                self.children = children.unwrap_or_default();
            }
        }
        self.rebuild();
    }

    fn typed_path(&self) -> Option<(PathBuf, String)> {
        let query = self.query.as_str();
        let separators = |ch: char| ch == '/' || ch == MAIN_SEPARATOR;
        let path_like = query.contains(separators) || matches!(query, "~" | "." | "..");
        if !path_like {
            return None;
        }
        let whole = matches!(query, "~" | "." | "..")
            || query.ends_with(separators)
            || query.ends_with(&format!("{MAIN_SEPARATOR}.."))
            || query.ends_with("/..");
        let (dir, prefix) = if whole {
            (query, "")
        } else {
            let at = query.rfind(separators)? + 1;
            query.split_at(at)
        };
        Some((self.expand(dir), prefix.to_string()))
    }

    fn expand(&self, typed: &str) -> PathBuf {
        let path = match (typed.strip_prefix('~'), &self.home) {
            (Some(""), Some(home)) => home.clone(),
            (Some(rest), Some(home)) if rest.starts_with(['/', MAIN_SEPARATOR]) => {
                home.join(rest.trim_start_matches(['/', MAIN_SEPARATOR]))
            }
            _ => self.browse.join(typed),
        };
        let mut clean = PathBuf::new();
        for part in path.components() {
            match part {
                Component::CurDir => {}
                Component::ParentDir => {
                    clean.pop();
                }
                other => clean.push(other),
            }
        }
        clean
    }

    fn refresh(&mut self) {
        let dir = self
            .typed_path()
            .map_or_else(|| self.browse.clone(), |(dir, _)| dir);
        if self.listed.as_ref() != Some(&dir) {
            self.listed = Some(dir.clone());
            self.children.clear();
            self.unreadable = false;
            self.load("folder-list", move || Loaded::Folder {
                children: child_folders(&dir),
                dir,
            });
        }
        self.rebuild();
    }

    fn rebuild(&mut self) {
        let kept = self.rows.get(self.selected).cloned();
        let row = |kind| {
            move |path: &PathBuf| Row {
                kind,
                path: path.clone(),
            }
        };
        let mut rows = Vec::new();
        if let Some((dir, prefix)) = self.typed_path() {
            if prefix.is_empty() && !self.unreadable {
                rows.push(Row {
                    kind: RowKind::Here,
                    path: dir,
                });
            }
            let wanted = prefix.to_lowercase();
            let mut matches: Vec<&PathBuf> = self
                .children
                .iter()
                .filter(|path| visible(path, &wanted))
                .filter(|path| leaf(path).to_lowercase().starts_with(&wanted))
                .collect();
            matches.sort_by_key(|path| leaf(path) != prefix);
            rows.extend(matches.into_iter().map(row(RowKind::Child)));
        } else if self.query.is_empty() {
            if self.browse == self.current {
                rows.extend(self.recent.iter().map(row(RowKind::Recent)));
            } else {
                rows.push(Row {
                    kind: RowKind::Here,
                    path: self.browse.clone(),
                });
            }
            if let Some(parent) = self.browse.parent() {
                rows.push(Row {
                    kind: RowKind::Parent,
                    path: parent.to_path_buf(),
                });
            }
            rows.extend(
                self.children
                    .iter()
                    .filter(|path| visible(path, ""))
                    .map(row(RowKind::Child)),
            );
        } else {
            let wanted = self.query.to_lowercase();
            rows.extend(
                self.recent
                    .iter()
                    .filter(|path| self.shown(path).to_lowercase().contains(&wanted))
                    .map(row(RowKind::Recent)),
            );
            rows.extend(
                self.children
                    .iter()
                    .filter(|path| visible(path, &wanted))
                    .filter(|path| leaf(path).to_lowercase().contains(&wanted))
                    .map(row(RowKind::Child)),
            );
        }
        self.rows = rows;
        let position = |wanted: &dyn Fn(&Row) -> bool| self.rows.iter().position(wanted);
        let back = self
            .return_to
            .as_ref()
            .and_then(|path| position(&|row| row.kind == RowKind::Child && &row.path == path));
        if back.is_some() {
            self.return_to = None;
        }
        self.selected = back
            .or_else(|| kept.and_then(|kept| position(&|row| *row == kept)))
            .unwrap_or_else(|| self.selected.min(self.rows.len().saturating_sub(1)));
    }

    fn shown(&self, path: &Path) -> String {
        display_path_with_home(path, self.home.as_deref())
    }

    fn edit(&mut self, change: impl FnOnce(&mut String)) -> ViewAction {
        change(&mut self.query);
        self.rows.clear();
        self.selected = 0;
        self.scroll.set(0);
        self.refresh();
        ViewAction::None
    }

    fn browse_to(&mut self, dir: PathBuf) -> ViewAction {
        self.return_to = (self.browse.parent() == Some(dir.as_path())).then(|| self.browse.clone());
        self.browse = dir;
        self.edit(String::clear)
    }

    fn look_inside(&mut self) -> ViewAction {
        let Some(row) = self.rows.get(self.selected).cloned() else {
            return ViewAction::None;
        };
        if self.typed_path().is_some() && row.kind == RowKind::Child {
            let mut completed = self.shown(&row.path);
            completed.push(MAIN_SEPARATOR);
            return self.edit(|query| *query = completed);
        }
        self.browse_to(row.path)
    }

    fn choose(&mut self) -> ViewAction {
        let Some(row) = self.rows.get(self.selected).cloned() else {
            return ViewAction::None;
        };
        if row.kind == RowKind::Parent {
            return self.browse_to(row.path);
        }
        ViewAction::EmitAndClose(ViewEvent::CommandPaletteSelected {
            action: CommandPaletteAction::ExecuteCommand {
                command: format!("/cd {}", row.path.display()),
            },
        })
    }

    fn step(&mut self, motion: Motion) -> bool {
        match list_nav::apply(self.selected, self.rows.len(), self.page.get(), motion) {
            Some(next) => {
                self.selected = next;
                true
            }
            None => false,
        }
    }

    fn visuals(&self) -> Vec<Visual> {
        let mut out = Vec::with_capacity(self.rows.len() + 2);
        let mut section = None;
        for (index, row) in self.rows.iter().enumerate() {
            let recent = row.kind == RowKind::Recent;
            if section != Some(recent) {
                section = Some(recent);
                let heading = if recent {
                    tr(self.locale, MessageId::WorkspacePickerRecent).into_owned()
                } else {
                    let dir = self.listed.as_deref().unwrap_or(&self.browse);
                    tr(self.locale, MessageId::WorkspacePickerInside)
                        .replace("{path}", &self.shown(dir))
                };
                out.push(Visual::Heading(heading));
            }
            out.push(Visual::Row(index));
        }
        out
    }

    fn untrusted(&self) -> bool {
        let Some(row) = self
            .rows
            .get(self.selected)
            .filter(|row| row.kind != RowKind::Parent)
        else {
            return false;
        };
        let mut known = self.trust.borrow_mut();
        if known.as_ref().is_none_or(|(path, _)| *path != row.path) {
            *known = Some((
                row.path.clone(),
                codewhale_runtime::config::is_workspace_trusted(&row.path),
            ));
        }
        known.as_ref().is_some_and(|(_, trusted)| !trusted)
    }

    fn notes(&self, width: usize) -> Vec<(String, bool)> {
        let mut out = Vec::new();
        if self.has_conversation {
            let moves = tr(self.locale, MessageId::WorkspacePickerMoves);
            out.extend(wrap_rows(&moves, width).into_iter().map(|row| (row, false)));
        }
        if self.untrusted() {
            let warning = tr(self.locale, MessageId::WorkspacePickerUntrusted);
            out.extend(
                wrap_rows(&warning, width)
                    .into_iter()
                    .map(|row| (row, true)),
            );
        }
        out
    }

    fn row_line(&self, index: usize, width: usize) -> Line<'static> {
        let row = &self.rows[index];
        let selected = index == self.selected;
        let ascii = crate::tui::color_compat::ascii_safe_enabled();
        let marker = format!("{} ", codewhale_tui_kit::glyphs::selection_marker(selected));
        let enters = matches!(row.kind, RowKind::Recent | RowKind::Child);
        let tail = match (enters, ascii) {
            (true, true) => " > ",
            (true, false) => " › ",
            _ => "",
        };
        let label = match row.kind {
            RowKind::Recent => self.shown(&row.path),
            RowKind::Child => leaf(&row.path).to_string(),
            RowKind::Here => tr(self.locale, MessageId::WorkspacePickerUseThis)
                .replace("{path}", &self.shown(&row.path)),
            RowKind::Parent => format!("..  {}", self.shown(&row.path)),
        };
        let room = width.saturating_sub(marker.width() + tail.width());
        let label = truncate_left(&label, room);
        let gap = " ".repeat(room.saturating_sub(label.width()));
        if selected {
            let style = menu_style::selected_row_style();
            return pad_selected_line(
                Line::from(Span::styled(format!("{marker}{label}{gap}{tail}"), style)),
                width,
                style,
            );
        }
        Line::from(vec![
            Span::styled(marker, Style::default().fg(palette::TEXT_MUTED)),
            Span::styled(label, Style::default().fg(palette::TEXT_PRIMARY)),
            Span::raw(gap),
            Span::styled(tail, Style::default().fg(palette::TEXT_MUTED)),
        ])
    }
}

fn leaf(path: &Path) -> &str {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
}

fn visible(path: &Path, wanted: &str) -> bool {
    wanted.starts_with('.') || !leaf(path).starts_with('.')
}

fn child_folders(dir: &Path) -> Option<Vec<PathBuf>> {
    let mut children: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|entry| entry.file_name().to_str().is_some())
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .take(MAX_CHILDREN)
        .collect();
    children.sort_by_cached_key(|path| leaf(path).to_lowercase());
    Some(children)
}

fn recent_folders(current: &Path) -> Vec<PathBuf> {
    let Ok(manager) = codewhale_engine::session_manager::SessionManager::default_location() else {
        return Vec::new();
    };
    let mut seen = std::collections::HashSet::new();
    codewhale_engine::visible_sessions_lenient(&manager)
        .into_iter()
        .map(|session| session.workspace)
        .filter(|path| path.is_absolute() && path != current)
        .filter(|path| seen.insert(path.clone()))
        .filter(|path| path.to_str().is_some() && path.is_dir())
        .take(MAX_RECENT)
        .collect()
}

impl ModalView for FolderPickerView {
    fn kind(&self) -> ModalKind {
        ModalKind::FolderPicker
    }

    fn set_locale(&mut self, locale: Locale) {
        self.locale = locale;
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn handle_key(&mut self, key: KeyEvent) -> ViewAction {
        match list_nav::motion_while_typing(&key) {
            Some(Motion::RegionNext) => return self.look_inside(),
            Some(Motion::RegionPrev) => {
                return match self.browse.parent().map(Path::to_path_buf) {
                    Some(parent) => self.browse_to(parent),
                    None => ViewAction::None,
                };
            }
            Some(motion) if self.step(motion) => return ViewAction::None,
            _ => {}
        }
        match key.code {
            KeyCode::Esc => ViewAction::Close,
            KeyCode::Enter => self.choose(),
            KeyCode::Backspace => self.edit(|query| {
                query.pop();
            }),
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.edit(String::clear)
            }
            KeyCode::Char(ch)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    && !ch.is_control() =>
            {
                self.edit(|query| query.push(ch))
            }
            _ => ViewAction::None,
        }
    }

    fn handle_paste(&mut self, text: &str) -> bool {
        let line: String = text
            .trim()
            .chars()
            .map(|ch| if ch.is_control() { ' ' } else { ch })
            .collect();
        self.edit(|query| query.push_str(&line));
        true
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) -> ViewAction {
        match mouse.kind {
            MouseEventKind::ScrollUp => {
                self.step(Motion::Prev);
                ViewAction::None
            }
            MouseEventKind::ScrollDown => {
                self.step(Motion::Next);
                ViewAction::None
            }
            MouseEventKind::Down(MouseButton::Left) => {
                let hit = self
                    .hits
                    .borrow()
                    .iter()
                    .find(|hit| crate::tui::mouse_ui::mouse_hits_rect(mouse, Some(hit.area)))
                    .copied();
                let Some(hit) = hit else {
                    return ViewAction::None;
                };
                let again = hit.row == self.selected;
                self.selected = hit.row;
                let parent = self
                    .rows
                    .get(hit.row)
                    .is_some_and(|row| row.kind == RowKind::Parent);
                if hit.enters {
                    self.look_inside()
                } else if again || parent {
                    self.choose()
                } else {
                    ViewAction::None
                }
            }
            _ => ViewAction::None,
        }
    }

    fn tick(&mut self) -> ViewAction {
        let loaded = self
            .inbox
            .lock()
            .map(|mut inbox| std::mem::take(&mut *inbox))
            .unwrap_or_default();
        if loaded.is_empty() {
            return ViewAction::None;
        }
        for item in loaded {
            self.install(item);
        }
        ViewAction::Redraw
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        let inner = render_rounded_surface(
            area,
            buf,
            tr(self.locale, MessageId::WorkspacePickerTitle).into_owned(),
            Some(truncate_left(
                &self.shown(&self.current),
                usize::from(area.width / 2),
            )),
            true,
        );
        let action = |id| tr(self.locale, id).into_owned();
        let content = render_rounded_footer(
            inner,
            buf,
            &[
                ActionHint::new("Enter", action(MessageId::PickerActionSwitch)),
                ActionHint::new("Tab", action(MessageId::WorkspacePickerActionOpen)),
                ActionHint::new("Esc", action(MessageId::PickerActionCancel)),
            ],
        );
        self.hits.borrow_mut().clear();
        if content.height == 0 || content.width == 0 {
            return;
        }
        let width = usize::from(content.width);
        let cursor = Span::styled(
            " ",
            Style::default()
                .fg(palette::COMPOSER_BG)
                .bg(palette::WHALE_ACTION),
        );
        let mut head = vec![Span::styled(
            "> ",
            Style::default().fg(palette::WHALE_ACTION).bold(),
        )];
        if self.query.is_empty() {
            head.push(cursor);
            head.push(Span::styled(
                format!(" {}", action(MessageId::WorkspacePickerHint)),
                Style::default().fg(palette::TEXT_MUTED),
            ));
        } else {
            head.push(Span::styled(
                truncate_left(&self.query, width.saturating_sub(3)),
                Style::default().fg(palette::TEXT_PRIMARY),
            ));
            head.push(cursor);
        }
        Paragraph::new(Line::from(head)).render(
            Rect {
                height: 1,
                ..content
            },
            buf,
        );
        let mut y = content.y + 1;
        if content.height >= NOTE_MIN_HEIGHT {
            for (note, warning) in self.notes(width) {
                let ink = if warning {
                    palette::STATUS_WARNING
                } else {
                    palette::TEXT_SOFT
                };
                if y + 4 > content.bottom() {
                    break;
                }
                Paragraph::new(Span::styled(note, Style::default().fg(ink)))
                    .render(Rect::new(content.x, y, content.width, 1), buf);
                y += 1;
            }
        }
        let list = Rect::new(
            content.x,
            y,
            content.width,
            content.bottom().saturating_sub(y),
        );
        if list.height == 0 {
            return;
        }
        let visuals = self.visuals();
        if visuals.is_empty() {
            Paragraph::new(Span::styled(
                format!("  {}", action(MessageId::WorkspacePickerNoMatch)),
                Style::default().fg(palette::TEXT_MUTED),
            ))
            .render(list, buf);
            return;
        }
        let height = usize::from(list.height);
        self.page.set(height.saturating_sub(1).max(1));
        let at = visuals
            .iter()
            .position(|visual| matches!(visual, Visual::Row(index) if *index == self.selected))
            .unwrap_or_default();
        let lead =
            usize::from(at > 0 && matches!(visuals[at - 1], Visual::Heading(_)) && height > 1);
        let scroll = self
            .scroll
            .get()
            .clamp((at + 1).saturating_sub(height), at - lead)
            .min(visuals.len().saturating_sub(height));
        self.scroll.set(scroll);
        let list = render_panel_scroll_rail(list, buf, visuals.len(), scroll, height, true);
        for (offset, visual) in visuals.iter().skip(scroll).take(height).enumerate() {
            let area = Rect::new(list.x, list.y + offset as u16, list.width, 1);
            match visual {
                Visual::Heading(text) => Paragraph::new(Span::styled(
                    truncate_left(text, usize::from(list.width)),
                    Style::default().fg(palette::TEXT_MUTED).bold(),
                ))
                .render(area, buf),
                Visual::Row(index) => {
                    Paragraph::new(self.row_line(*index, usize::from(list.width)))
                        .render(area, buf);
                    let mut hits = self.hits.borrow_mut();
                    let enters = matches!(self.rows[*index].kind, RowKind::Recent | RowKind::Child)
                        && area.width > ENTER_ZONE * 2;
                    if enters {
                        hits.push(RowHit {
                            area: Rect::new(area.right() - ENTER_ZONE, area.y, ENTER_ZONE, 1),
                            row: *index,
                            enters: true,
                        });
                    }
                    hits.push(RowHit {
                        area,
                        row: *index,
                        enters: false,
                    });
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "folder_picker/tests.rs"]
mod tests;
