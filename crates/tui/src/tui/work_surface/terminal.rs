//! A view of the model's workspace-scoped PTYs, with ordered human input.
//!
//! Shell creation, input and reads run on one dedicated blocking worker;
//! the UI applies new output to the selected PTY screen.

use codewhale_localization::MessageId;
use crossterm::event::KeyEvent;
#[cfg(all(unix, not(target_env = "ohos")))]
use crossterm::event::{KeyCode, KeyModifiers};
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::{Frame, layout::Rect, prelude::Widget, style::Style, text::Line, widgets::Paragraph};

#[cfg(all(unix, not(target_env = "ohos")))]
use super::model::RailPanel;
use crate::tui::app::App;
use crate::tui::shell_key_routing::ShellBindingId;
#[cfg(all(unix, not(target_env = "ohos")))]
use crate::tui::shell_key_routing::{binding, display_chord};

#[cfg(all(unix, not(target_env = "ohos")))]
use codewhale_engine::tools::terminal_session::{self, TerminalSessionInfo};
#[cfg(all(unix, not(target_env = "ohos")))]
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant},
};

#[cfg(all(unix, not(target_env = "ohos")))]
#[derive(Debug, Default)]
pub(super) struct TerminalDock {
    #[cfg(all(unix, not(target_env = "ohos")))]
    workspace: PathBuf,
    live: LiveTerminals,
    #[cfg(all(unix, not(target_env = "ohos")))]
    worker: Option<Worker>,
    #[cfg(all(unix, not(target_env = "ohos")))]
    sessions: Vec<TerminalSessionInfo>,
    #[cfg(all(unix, not(target_env = "ohos")))]
    commands: Vec<codewhale_engine::tools::shell::ShellJobSnapshot>,
    #[cfg(all(unix, not(target_env = "ohos")))]
    selected: Option<String>,
    #[cfg(all(unix, not(target_env = "ohos")))]
    command_output: Vec<u8>,
    screens: VecDeque<PtyScreen>,
    pending_output: Option<terminal_session::OutputChunk>,
    #[cfg(all(unix, not(target_env = "ohos")))]
    dropped: u64,
    #[cfg(all(unix, not(target_env = "ohos")))]
    last_poll: Option<Instant>,
    #[cfg(all(unix, not(target_env = "ohos")))]
    refreshing: bool,
    #[cfg(all(unix, not(target_env = "ohos")))]
    size: Option<(u16, u16)>,
    #[cfg(all(unix, not(target_env = "ohos")))]
    lost: bool,
    #[cfg(all(unix, not(target_env = "ohos")))]
    creating: bool,
    #[cfg(all(unix, not(target_env = "ohos")))]
    session_tabs: Vec<(String, Rect)>,
    #[cfg(all(unix, not(target_env = "ohos")))]
    scroll: usize,
    #[cfg(all(unix, not(target_env = "ohos")))]
    error: Option<String>,
}

#[cfg(all(unix, not(target_env = "ohos")))]
#[derive(Debug, Default)]
struct LiveTerminals {
    owner: String,
    count: usize,
    pending: Option<mpsc::Receiver<usize>>,
    checked: Option<Instant>,
}

#[cfg(all(unix, not(target_env = "ohos")))]
fn count_active(sessions: &[TerminalSessionInfo]) -> usize {
    use terminal_session::DurableTerminalState::{Idle, Running};

    sessions
        .iter()
        .filter(|session| session.exit_code.is_none() && matches!(session.state, Running | Idle))
        .count()
}

#[cfg(all(unix, not(target_env = "ohos")))]
impl LiveTerminals {
    fn poll(&mut self, workspace: &std::path::Path, owner: Option<&str>) -> bool {
        let previous = self.count;
        let owner = owner.unwrap_or_default();
        if owner != self.owner {
            *self = Self {
                owner: owner.to_owned(),
                ..Self::default()
            };
        }
        if let Some(pending) = &self.pending {
            match pending.try_recv() {
                Ok(count) => self.count = count,
                Err(mpsc::TryRecvError::Disconnected) => self.count = 0,
                Err(mpsc::TryRecvError::Empty) => return false,
            }
            self.pending = None;
        }
        if !owner.is_empty()
            && self
                .checked
                .is_none_or(|last| last.elapsed() >= Duration::from_secs(1))
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            let workspace = workspace.to_owned();
            let owner = owner.to_owned();
            let (tx, rx) = mpsc::sync_channel(1);
            self.pending = Some(rx);
            self.checked = Some(Instant::now());
            runtime.spawn_blocking(move || {
                let count = terminal_session::owned_sessions(&workspace, &owner)
                    .map_or(0, |sessions| count_active(&sessions));
                let _ = tx.send(count);
            });
        }
        self.count != previous
    }
}

pub(super) fn live_count(app: &App) -> usize {
    #[cfg(all(unix, not(target_env = "ohos")))]
    {
        let dock = &app.work_surface.terminal;
        if dock.workspace == app.workspace
            && app.current_session_id.as_deref() == Some(dock.live.owner.as_str())
        {
            return dock.live.count;
        }
    }
    #[cfg(any(not(unix), target_env = "ohos"))]
    let _ = app;
    0
}

#[cfg(all(unix, not(target_env = "ohos")))]
struct PtyScreen {
    id: String,
    parser: tui_term::vt100::Parser,
    next: u64,
    omitted: u64,
    control: OutputControl,
}

#[cfg(all(unix, not(target_env = "ohos")))]
#[derive(Debug, Default)]
enum OutputControl {
    #[default]
    Ground,
    Escape,
    IgnoreOsc,
}

#[cfg(all(unix, not(target_env = "ohos")))]
impl std::fmt::Debug for PtyScreen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PtyScreen")
            .field("id", &self.id)
            .field("next", &self.next)
            .finish_non_exhaustive()
    }
}

#[cfg(all(unix, not(target_env = "ohos")))]
impl PtyScreen {
    const SCROLLBACK_ROWS: usize = 256;

    fn new(id: String, size: (u16, u16)) -> Self {
        Self {
            id,
            parser: tui_term::vt100::Parser::new(size.0, size.1, Self::SCROLLBACK_ROWS),
            next: 0,
            omitted: 0,
            control: OutputControl::Ground,
        }
    }

    fn apply(&mut self, mut chunk: terminal_session::OutputChunk) {
        if chunk.offset > self.next {
            self.omitted += chunk.offset - self.next;
            let size = self.parser.screen().size();
            self.parser = tui_term::vt100::Parser::new(size.0, size.1, Self::SCROLLBACK_ROWS);
            self.control = OutputControl::Ground;
        }
        let skip = usize::try_from(self.next.saturating_sub(chunk.offset)).unwrap_or(usize::MAX);
        let Some(bytes) = chunk.bytes.get_mut(skip..) else {
            return;
        };
        for byte in bytes.iter_mut() {
            self.control = match (&self.control, *byte) {
                (_, 0x1b) => OutputControl::Escape,
                (OutputControl::Escape, b']') => {
                    const PRIVATE_MESSAGE: u8 = b'^';
                    *byte = PRIVATE_MESSAGE;
                    OutputControl::IgnoreOsc
                }
                (OutputControl::IgnoreOsc, 7) => {
                    *byte = 0x18;
                    OutputControl::Ground
                }
                (_, 0x18 | 0x1a) => OutputControl::Ground,
                (OutputControl::IgnoreOsc, _) => OutputControl::IgnoreOsc,
                (OutputControl::Escape, 0..=0x1f | 0x7f..=0xff) => OutputControl::Escape,
                _ => OutputControl::Ground,
            };
        }
        self.parser.process(bytes);
        self.next = chunk.next_cursor;
    }

    fn render(&self, area: Rect, buf: &mut ratatui::buffer::Buffer, style: Style, focused: bool) {
        use tui_term::widget::{Cursor, PseudoTerminal};
        PseudoTerminal::new(self.parser.screen())
            .cursor(Cursor::default().visibility(focused))
            .render(area, buf);
        for y in area.top()..area.bottom() {
            for x in area.left()..area.right() {
                let cell = &mut buf[(x, y)];
                if cell.fg == ratatui::style::Color::Reset {
                    cell.fg = style.fg.unwrap_or_default();
                }
                if cell.bg == ratatui::style::Color::Reset {
                    cell.bg = style.bg.unwrap_or_default();
                }
                if x + 1 == area.right() && unicode_width::UnicodeWidthStr::width(cell.symbol()) > 1
                {
                    cell.set_symbol(" ");
                }
            }
        }
    }
}

#[cfg(all(unix, not(target_env = "ohos")))]
impl TerminalDock {
    fn select(&mut self, id: String) {
        self.selected = Some(id);
        self.pending_output = None;
        self.command_output.clear();
        self.dropped = self.selected_screen().map_or(0, |screen| screen.omitted);
        self.error = None;
        self.size = None;
        self.last_poll = None;
        self.lost = false;
        self.scroll = 0;
        if let Some(screen) = self
            .screens
            .iter_mut()
            .find(|screen| Some(&screen.id) == self.selected.as_ref())
        {
            screen.parser.screen_mut().set_scrollback(0);
        }
    }

    fn selected_screen(&self) -> Option<&PtyScreen> {
        self.screens
            .iter()
            .find(|screen| Some(&screen.id) == self.selected.as_ref())
    }

    fn screen_at_size(&mut self, id: &str, size: (u16, u16)) -> &mut PtyScreen {
        if self.screens.back().is_none_or(|screen| screen.id != id) {
            let screen = self
                .screens
                .iter()
                .position(|screen| screen.id == id)
                .and_then(|index| self.screens.remove(index))
                .unwrap_or_else(|| PtyScreen::new(id.to_owned(), size));
            if self.screens.len() == 4 {
                self.screens.pop_front();
            }
            self.screens.push_back(screen);
        }
        let screen = self.screens.back_mut().expect("selected screen");
        if screen.parser.screen().size() != size {
            screen.parser.screen_mut().set_size(size.0, size.1);
        }
        screen
    }

    fn scroll_by(&mut self, up: bool, rows: usize) {
        let moved = |current: usize| {
            if up {
                current.saturating_add(rows)
            } else {
                current.saturating_sub(rows)
            }
        };
        if let Some(screen) = self
            .screens
            .iter_mut()
            .find(|screen| Some(&screen.id) == self.selected.as_ref())
        {
            let scroll = moved(screen.parser.screen().scrollback());
            screen.parser.screen_mut().set_scrollback(scroll);
        } else {
            self.scroll = moved(self.scroll);
        }
    }
}

// A copied presentation must not share an input queue or steal replies.
#[cfg(all(unix, not(target_env = "ohos")))]
impl Clone for TerminalDock {
    fn clone(&self) -> Self {
        Self::default()
    }
}

#[cfg(all(unix, not(target_env = "ohos")))]
#[derive(Debug)]
struct Worker {
    requests: mpsc::SyncSender<Request>,
    replies: mpsc::Receiver<Reply>,
}

#[cfg(all(unix, not(target_env = "ohos")))]
#[derive(Debug)]
enum Request {
    Refresh {
        selected: Option<String>,
        cursor: u64,
        session: String,
    },
    Create {
        policy: codewhale_sandbox::SandboxPolicy,
        owner: String,
    },
    Input {
        name: String,
        id: String,
        bytes: Vec<u8>,
        policy: codewhale_sandbox::SandboxPolicy,
    },
    Resize {
        name: String,
        id: String,
        rows: u16,
        cols: u16,
    },
}

#[cfg(all(unix, not(target_env = "ohos")))]
#[derive(Debug)]
enum Reply {
    Snapshot {
        requested: Option<String>,
        sessions: Vec<TerminalSessionInfo>,
        output: Option<terminal_session::OutputChunk>,
        commands: Vec<codewhale_engine::tools::shell::ShellJobSnapshot>,
    },
    Created(String),
    InputWritten(String),
    Error(String),
}

#[cfg(all(unix, not(target_env = "ohos")))]
impl Worker {
    fn start(
        workspace: PathBuf,
        shell_manager: codewhale_engine::tools::shell::SharedShellManager,
    ) -> Result<Self, String> {
        let (requests, incoming) = mpsc::sync_channel(128);
        let (outgoing, replies) = mpsc::sync_channel(32);
        std::thread::Builder::new()
            .name("terminal-dock".into())
            .spawn(move || {
                while let Ok(request) = incoming.recv() {
                    let reply = match request {
                        Request::Refresh {
                            selected,
                            cursor,
                            session,
                        } => match terminal_session::inspect_workspace_since(
                            &workspace,
                            selected.as_deref(),
                            Some(cursor),
                        ) {
                            Ok((sessions, output)) => Reply::Snapshot {
                                requested: selected,
                                sessions,
                                output,
                                commands: shell_manager
                                    .lock()
                                    .map(|mut manager| {
                                        dock_commands(manager.list_jobs_for_session(&session))
                                    })
                                    .unwrap_or_default(),
                            },
                            Err(error) => Reply::Error(error),
                        },
                        Request::Create { policy, owner } => {
                            let name =
                                format!("user-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
                            match terminal_session::get_or_create(
                                &owner,
                                &name,
                                &workspace,
                                policy,
                                &shell_manager,
                            )
                            .and_then(|_| terminal_session::inspect_workspace(&workspace, None))
                            {
                                Ok((sessions, _)) => {
                                    match sessions.into_iter().find(|session| session.name == name)
                                    {
                                        Some(session) => Reply::Created(session.id),
                                        None => Reply::Error("created terminal disappeared".into()),
                                    }
                                }
                                Err(error) => Reply::Error(error),
                            }
                        }
                        Request::Input {
                            name,
                            id,
                            bytes,
                            policy,
                        } => {
                            match terminal_session::write_dock_input(
                                &workspace, &name, &id, &bytes, &policy,
                            ) {
                                Ok(()) => Reply::InputWritten(id),
                                Err(error) => Reply::Error(error),
                            }
                        }
                        Request::Resize {
                            name,
                            id,
                            rows,
                            cols,
                        } => {
                            let result = terminal_session::resize_dock_session(
                                &workspace, &name, &id, rows, cols,
                            );
                            match result {
                                Ok(()) => continue,
                                Err(error) => Reply::Error(error),
                            }
                        }
                    };
                    if outgoing.send(reply).is_err() {
                        break;
                    }
                }
            })
            .map_err(|error| error.to_string())?;
        Ok(Self { requests, replies })
    }
}

#[cfg(all(unix, not(target_env = "ohos")))]
const COMMAND_TAB_PREFIX: &str = "cmd:";

#[cfg(all(unix, not(target_env = "ohos")))]
const FINISHED_COMMAND_TABS: usize = 5;

#[cfg(all(unix, not(target_env = "ohos")))]
fn clipped_command_label(command: &str) -> String {
    let mut graphemes = unicode_segmentation::UnicodeSegmentation::graphemes(command, true);
    let mut label: String = graphemes.by_ref().take(32).collect();
    if graphemes.next().is_some() {
        label.push('…');
    }
    label
}

#[cfg(all(unix, not(target_env = "ohos")))]
fn command_job_id(tab: &str) -> Option<&str> {
    tab.strip_prefix(COMMAND_TAB_PREFIX)
}

#[cfg(all(unix, not(target_env = "ohos")))]
fn command_tab_id(job: &codewhale_engine::tools::shell::ShellJobSnapshot) -> String {
    format!("{COMMAND_TAB_PREFIX}{}", job.id)
}

#[cfg(all(unix, not(target_env = "ohos")))]
fn dock_commands(
    jobs: Vec<codewhale_engine::tools::shell::ShellJobSnapshot>,
) -> Vec<codewhale_engine::tools::shell::ShellJobSnapshot> {
    use codewhale_engine::tools::shell::ShellStatus;
    let (mut running, mut finished): (Vec<_>, Vec<_>) = jobs
        .into_iter()
        .partition(|job| job.status == ShellStatus::Running);
    finished.sort_by_key(|job| std::cmp::Reverse(job.finished_at));
    finished.truncate(FINISHED_COMMAND_TABS);
    running.extend(finished);
    running
}

#[cfg(all(unix, not(target_env = "ohos")))]
fn command_output(job: &codewhale_engine::tools::shell::ShellJobSnapshot) -> Vec<u8> {
    let mut output = job.stdout_tail.clone();
    if !job.stderr_tail.is_empty() {
        if !output.is_empty() && !output.ends_with('\n') {
            output.push('\n');
        }
        output.push_str(&job.stderr_tail);
    }
    output.into_bytes()
}

#[cfg(all(unix, not(target_env = "ohos")))]
fn tab_ids(dock: &TerminalDock) -> Vec<String> {
    dock.sessions
        .iter()
        .map(|session| session.id.clone())
        .chain(dock.commands.iter().map(command_tab_id))
        .collect()
}

#[cfg(all(unix, not(target_env = "ohos")))]
fn policy(app: &App) -> codewhale_sandbox::SandboxPolicy {
    codewhale_engine::core::authority::sandbox_policy_for_turn(
        app.mode,
        app.approval_mode,
        app.configured_sandbox_mode.as_deref(),
        &app.workspace,
        codewhale_engine::core::authority::SandboxNetworkAccess::from_config(
            app.configured_sandbox_network,
        ),
    )
}

/// Called by the existing event loop, including when another panel is open.
pub(crate) fn poll(app: &mut App) {
    #[cfg(all(unix, not(target_env = "ohos")))]
    {
        let visible = app.work_surface.panel == RailPanel::Terminal
            && !app.work_surface.dismissed
            && app.work_surface.explicit_view;
        let session_id = app.current_session_id.clone().unwrap_or_default();
        let dock = &mut app.work_surface.terminal;
        if dock.workspace != app.workspace {
            *dock = TerminalDock {
                workspace: app.workspace.clone(),
                ..Default::default()
            };
        }
        if app.work_surface.placement != super::WorkSurfacePlacement::Off {
            app.needs_redraw |= dock
                .live
                .poll(&dock.workspace, app.current_session_id.as_deref());
        }
        tracing::trace!(
            target: "codewhale::terminal_dock",
            visible,
            refreshing = dock.refreshing,
            selected = ?dock.selected,
            last_poll_age_ms = ?dock.last_poll.map(|last| last.elapsed().as_millis()),
            "poll"
        );
        if visible && dock.worker.is_none() && dock.error.is_none() {
            let shell_manager = app
                .runtime_services
                .shell_manager
                .clone()
                .unwrap_or_else(|| {
                    codewhale_engine::tools::shell::new_shared_shell_manager(app.workspace.clone())
                });
            match Worker::start(app.workspace.clone(), shell_manager) {
                Ok(worker) => dock.worker = Some(worker),
                Err(error) => dock.error = Some(error),
            }
        }
        while let Some(reply) = dock
            .worker
            .as_ref()
            .and_then(|worker| worker.replies.try_recv().ok())
        {
            match reply {
                Reply::Snapshot {
                    requested,
                    sessions,
                    output,
                    commands,
                } => {
                    tracing::trace!(
                        target: "codewhale::terminal_dock",
                        requested = ?requested,
                        selected = ?dock.selected,
                        accepted = dock.selected == requested,
                        session_states = ?sessions.iter().map(|session| (&session.id, session.state)).collect::<Vec<_>>(),
                        output_bytes = output.as_ref().map_or(0, |chunk| chunk.bytes.len()),
                        "snapshot"
                    );
                    dock.refreshing = false;
                    if dock.selected != requested {
                        continue;
                    }
                    if dock.selected.is_none() {
                        dock.selected = sessions
                            .first()
                            .map(|session| session.id.clone())
                            .or_else(|| commands.first().map(command_tab_id));
                    }
                    let selected_command = dock
                        .selected
                        .as_deref()
                        .and_then(command_job_id)
                        .and_then(|id| commands.iter().find(|job| job.id == id));
                    dock.lost = dock.selected.is_some()
                        && selected_command.is_none()
                        && !sessions
                            .iter()
                            .any(|session| Some(&session.id) == dock.selected.as_ref());
                    let command_bytes = selected_command.map(command_output).unwrap_or_default();
                    let screen = dock.selected_screen();
                    let cursor = screen.map_or(0, |screen| screen.next);
                    let omitted = screen.map_or(0, |screen| screen.omitted);
                    let pending = output.filter(|chunk| chunk.next_cursor > cursor && !dock.lost);
                    let dropped = omitted
                        + pending
                            .as_ref()
                            .map_or(0, |chunk| chunk.offset.saturating_sub(cursor));
                    if dock.sessions != sessions
                        || dock.commands != commands
                        || dock.command_output != command_bytes
                        || dock.dropped != dropped
                        || pending.is_some()
                    {
                        app.needs_redraw = true;
                    }
                    if let Some(chunk) = pending {
                        dock.pending_output = Some(chunk);
                    }
                    dock.screens
                        .retain(|screen| sessions.iter().any(|session| session.id == screen.id));
                    dock.sessions = sessions;
                    dock.commands = commands;
                    dock.command_output = command_bytes;
                    dock.dropped = dropped;
                }
                Reply::Created(id) => {
                    dock.creating = false;
                    dock.select(id);
                    app.needs_redraw = true;
                }
                Reply::InputWritten(id) => {
                    if dock.selected.as_ref() == Some(&id) && dock.error.take().is_some() {
                        app.needs_redraw = true;
                    }
                }
                Reply::Error(error) => {
                    dock.creating = false;
                    dock.refreshing = false;
                    dock.error = Some(error);
                    app.needs_redraw = true;
                }
            }
        }
        if let Some(worker) = &dock.worker
            && visible
            && !dock.refreshing
            && dock
                .last_poll
                .is_none_or(|last| last.elapsed() >= Duration::from_millis(100))
        {
            match worker.requests.try_send(Request::Refresh {
                cursor: dock.selected_screen().map_or(0, |screen| screen.next),
                selected: dock.selected.clone(),
                session: session_id.clone(),
            }) {
                Ok(()) => {
                    dock.refreshing = true;
                    dock.last_poll = Some(Instant::now());
                }
                Err(error) => {
                    dock.error = Some(error.to_string());
                    app.needs_redraw = true;
                }
            }
        }
    }
    #[cfg(any(not(unix), target_env = "ohos"))]
    let _ = app;
}

#[cfg(all(unix, not(target_env = "ohos")))]
fn send(app: &mut App, request: Request) -> bool {
    let dock = &mut app.work_surface.terminal;
    let result = dock
        .worker
        .as_ref()
        .ok_or_else(|| "terminal is not ready".to_string())
        .and_then(|worker| {
            worker
                .requests
                .try_send(request)
                .map_err(|error| error.to_string())
        });
    let sent = result.is_ok();
    if let Err(error) = result {
        dock.error = Some(error);
    }
    dock.last_poll = None;
    app.needs_redraw = true;
    sent
}

pub(super) fn handle_key(app: &mut App, key: KeyEvent) -> bool {
    use crate::tui::shell_key_routing::route;
    let action = route(crate::tui::shell_key_routing::Focus::TerminalPanel, &key);
    if action == Some(ShellBindingId::TerminalDetach) {
        super::interaction::release_focus(app);
        return true;
    }
    // Shared shell shortcuts keep their meaning; ordinary Tab remains PTY input.
    if action.is_some_and(|id| {
        !matches!(
            id,
            ShellBindingId::TerminalNew
                | ShellBindingId::TerminalNext
                | ShellBindingId::TerminalPrevious
        )
    }) {
        return false;
    }
    #[cfg(all(unix, not(target_env = "ohos")))]
    {
        if action == Some(ShellBindingId::TerminalNew) {
            if app.work_surface.terminal.worker.is_none() {
                app.work_surface.terminal.error = None;
                poll(app);
                if app.work_surface.terminal.worker.is_none() {
                    return true;
                }
            }
            let dock = &mut app.work_surface.terminal;
            dock.select(uuid::Uuid::new_v4().to_string());
            dock.creating = true;
            let owner = app.current_session_id.clone().unwrap_or_default();
            let sent = send(
                app,
                Request::Create {
                    policy: policy(app),
                    owner,
                },
            );
            app.work_surface.terminal.creating = sent;
            return true;
        }
        if matches!(
            action,
            Some(ShellBindingId::TerminalNext | ShellBindingId::TerminalPrevious)
        ) {
            let dock = &mut app.work_surface.terminal;
            let tabs = tab_ids(dock);
            if !tabs.is_empty() {
                let current = tabs
                    .iter()
                    .position(|id| Some(id) == dock.selected.as_ref());
                let index = match (current, action) {
                    (Some(index), Some(ShellBindingId::TerminalPrevious)) => {
                        (index + tabs.len() - 1) % tabs.len()
                    }
                    (Some(index), _) => (index + 1) % tabs.len(),
                    (None, _) => 0,
                };
                dock.select(tabs[index].clone());
                app.needs_redraw = true;
            }
            return true;
        }
        if matches!(key.code, KeyCode::PageUp | KeyCode::PageDown) {
            let dock = &mut app.work_surface.terminal;
            dock.scroll_by(key.code == KeyCode::PageUp, 8);
            app.needs_redraw = true;
            return true;
        }
        if let Some(bytes) = key_bytes(key) {
            input(app, bytes);
        }
    }
    true
}

#[cfg(all(unix, not(target_env = "ohos")))]
fn input(app: &mut App, bytes: Vec<u8>) {
    let dock = &app.work_surface.terminal;
    if dock.selected.as_deref().and_then(command_job_id).is_some() {
        return;
    }
    if let Some(session) = dock
        .sessions
        .iter()
        .find(|session| Some(&session.id) == dock.selected.as_ref())
    {
        send(
            app,
            Request::Input {
                name: session.name.clone(),
                id: session.id.clone(),
                bytes,
                policy: policy(app),
            },
        );
    } else if !dock.sessions.is_empty() {
        app.work_surface.terminal.error = Some(app.tr(MessageId::TerminalDockLost).into_owned());
        app.needs_redraw = true;
    }
}

pub(crate) fn handle_paste(app: &mut App, text: &str) -> bool {
    if app.focus() != crate::tui::shell_key_routing::Focus::TerminalPanel
        || app.work_surface.last_area.is_none()
    {
        return false;
    }
    #[cfg(all(unix, not(target_env = "ohos")))]
    {
        // Paste is deliberate terminal input. Limit it before queuing, and
        // never pass terminal control sequences supplied by the clipboard.
        if text.len() > 64 * 1024
            || text
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
        {
            app.work_surface.terminal.error =
                Some(app.tr(MessageId::TerminalDockPasteRefused).into_owned());
        } else {
            input(
                app,
                text.replace("\r\n", "\n").replace('\r', "\n").into_bytes(),
            );
        }
        app.needs_redraw = true;
    }
    #[cfg(any(not(unix), target_env = "ohos"))]
    let _ = text;
    true
}

#[cfg(all(unix, not(target_env = "ohos")))]
fn key_bytes(key: KeyEvent) -> Option<Vec<u8>> {
    let control =
        key.modifiers.contains(KeyModifiers::CONTROL) && !key.modifiers.contains(KeyModifiers::ALT);
    let text = match key.code {
        KeyCode::Char(c) if control && c.is_ascii() => vec![(c.to_ascii_uppercase() as u8) & 0x1f],
        KeyCode::Char(c) => c.to_string().into_bytes(),
        KeyCode::Enter => b"\r".to_vec(),
        KeyCode::Tab => b"\t".to_vec(),
        KeyCode::Backspace => vec![0x7f],
        KeyCode::Up => b"\x1b[A".to_vec(),
        KeyCode::Down => b"\x1b[B".to_vec(),
        KeyCode::Right => b"\x1b[C".to_vec(),
        KeyCode::Left => b"\x1b[D".to_vec(),
        KeyCode::Home => b"\x1b[H".to_vec(),
        KeyCode::End => b"\x1b[F".to_vec(),
        KeyCode::Delete => b"\x1b[3~".to_vec(),
        _ => return None,
    };
    if key.modifiers.contains(KeyModifiers::ALT) && !key.modifiers.contains(KeyModifiers::CONTROL) {
        Some([vec![0x1b], text].concat())
    } else {
        Some(text)
    }
}

pub(super) fn render(frame: &mut Frame, area: Rect, app: &mut App) {
    let style = Style::default()
        .fg(app.ui_theme.text_body)
        .bg(app.ui_theme.composer_bg);
    let muted = Style::default()
        .fg(app.ui_theme.text_muted)
        .bg(app.ui_theme.composer_bg);
    let mut lines = Vec::new();
    #[cfg(all(unix, not(target_env = "ohos")))]
    {
        use ansi_to_tui::IntoText;
        let hints = app
            .tr(MessageId::TerminalDockControls)
            .replace(
                "{new}",
                &display_chord(binding(ShellBindingId::TerminalNew).footer_chord),
            )
            .replace(
                "{next}",
                &display_chord(binding(ShellBindingId::TerminalNext).footer_chord),
            )
            .replace(
                "{detach}",
                &display_chord(binding(ShellBindingId::TerminalDetach).footer_chord),
            );
        let dock = &app.work_surface.terminal;
        let mut session_tabs = Vec::new();
        // On compact hosts, remove help chrome before the shell's output.
        if area.height >= 4 {
            lines.push(Line::styled(hints, muted));
        }
        if dock.creating {
            lines.push(Line::styled(app.tr(MessageId::TerminalDockStarting), muted));
        } else if dock.lost {
            lines.push(Line::styled(app.tr(MessageId::TerminalDockLost), muted));
        } else if dock.sessions.is_empty() && dock.commands.is_empty() {
            lines.push(Line::styled(
                app.tr(MessageId::TerminalDockEmpty)
                    .replace("{new}", binding(ShellBindingId::TerminalNew).footer_chord),
                muted,
            ));
        } else if area.height >= 2 {
            let ordered = dock
                .sessions
                .iter()
                .filter(|session| Some(&session.id) == dock.selected.as_ref())
                .chain(
                    dock.sessions
                        .iter()
                        .filter(|session| Some(&session.id) != dock.selected.as_ref()),
                );
            let mut spans = Vec::new();
            let mut column = area.x;
            for session in ordered {
                let selected = Some(&session.id) == dock.selected.as_ref();
                let status = if let Some(code) = session.exit_code {
                    app.tr(MessageId::TerminalDockExited)
                        .replace("{code}", &code.to_string())
                } else {
                    match session.state {
                        terminal_session::DurableTerminalState::Running => {
                            app.tr(MessageId::SubagentsStatusRunning)
                        }
                        terminal_session::DurableTerminalState::Canceled => {
                            app.tr(MessageId::AutomationRunStatusCanceled)
                        }
                        terminal_session::DurableTerminalState::Failed => {
                            app.tr(MessageId::AutomationRunStatusFailed)
                        }
                        _ => app.tr(MessageId::TerminalDockLive),
                    }
                    .into_owned()
                };
                let activity = session
                    .last_activity
                    .map(|last| format!(" · {}s", last.elapsed().as_secs()))
                    .unwrap_or_default();
                let text = format!(
                    "{}{} ({status}{activity})  ",
                    if selected { "› " } else { "" },
                    session.name
                );
                let width = unicode_width::UnicodeWidthStr::width(text.as_str())
                    .min(usize::from(area.right().saturating_sub(column)))
                    as u16;
                if width == 0 {
                    break;
                }
                session_tabs.push((
                    session.id.clone(),
                    Rect::new(column, area.y.saturating_add(lines.len() as u16), width, 1),
                ));
                column = column.saturating_add(width);
                spans.push(ratatui::text::Span::styled(
                    text,
                    if selected && app.work_surface.focused {
                        style.bg(app.ui_theme.selection_bg)
                    } else {
                        style
                    },
                ));
            }
            for job in &dock.commands {
                let id = command_tab_id(job);
                let selected = Some(&id) == dock.selected.as_ref();
                let status = match job.exit_code {
                    Some(code)
                        if job.status != codewhale_engine::tools::shell::ShellStatus::Running =>
                    {
                        app.tr(MessageId::TerminalDockExited)
                            .replace("{code}", &code.to_string())
                    }
                    _ => app.tr(MessageId::SubagentsStatusRunning).into_owned(),
                };
                let command = clipped_command_label(&job.command);
                let text = format!(
                    "{}$ {command} ({status} · {}s)  ",
                    if selected { "› " } else { "" },
                    job.elapsed_ms / 1000
                );
                let width = unicode_width::UnicodeWidthStr::width(text.as_str())
                    .min(usize::from(area.right().saturating_sub(column)))
                    as u16;
                if width == 0 {
                    break;
                }
                session_tabs.push((
                    id,
                    Rect::new(column, area.y.saturating_add(lines.len() as u16), width, 1),
                ));
                column = column.saturating_add(width);
                spans.push(ratatui::text::Span::styled(
                    text,
                    if selected && app.work_surface.focused {
                        style.bg(app.ui_theme.selection_bg)
                    } else {
                        style
                    },
                ));
            }
            lines.push(Line::from(spans));
        }
        if let Some(error) = &dock.error {
            lines.push(Line::styled(
                app.tr(MessageId::TerminalDockError)
                    .replace("{error}", error),
                muted,
            ));
        }
        if dock.dropped > 0 {
            lines.push(Line::styled(
                app.tr(MessageId::TerminalDockDropped)
                    .replace("{count}", &dock.dropped.to_string()),
                muted,
            ));
        }
        let header = lines.len().min(usize::from(area.height)) as u16;
        let mut output_area = Rect::new(
            area.x,
            area.y.saturating_add(header),
            area.width.min(512),
            area.height.saturating_sub(header).min(256),
        );
        output_area = output_area.intersection(frame.area());
        let session = dock
            .sessions
            .iter()
            .find(|session| Some(&session.id) == dock.selected.as_ref())
            .map(|session| {
                (
                    session.id.clone(),
                    session.name.clone(),
                    session.exit_code.is_none(),
                )
            });
        let scroll = if dock.selected.as_deref().and_then(command_job_id).is_some() {
            let mut safe = String::new();
            codewhale_sanitize::sanitize::strip_ansi_keep_sgr_into(
                &String::from_utf8_lossy(&dock.command_output),
                &mut safe,
            );
            let output = safe.into_text().unwrap_or_default();
            let available = usize::from(area.height.saturating_sub(header));
            let scroll = dock
                .scroll
                .min(output.lines.len().saturating_sub(available));
            let skip = output
                .lines
                .len()
                .saturating_sub(available)
                .saturating_sub(scroll);
            lines.extend(output.lines.into_iter().skip(skip).take(available));
            scroll
        } else {
            0
        };
        Paragraph::new(lines)
            .style(style)
            .render(area, frame.buffer_mut());
        let dock = &mut app.work_surface.terminal;
        dock.session_tabs = session_tabs;
        dock.scroll = scroll;
        if let Some((id, name, running)) = session
            && !output_area.is_empty()
        {
            let size = (output_area.height, output_area.width);
            let pending = dock.pending_output.take();
            if pending
                .as_ref()
                .is_some_and(|chunk| chunk.next_cursor < chunk.total)
            {
                dock.last_poll = None;
            }
            let screen = dock.screen_at_size(&id, size);
            if let Some(chunk) = pending {
                screen.apply(chunk);
            }
            screen.render(
                output_area,
                frame.buffer_mut(),
                style,
                running && app.work_surface.focused,
            );
            if dock.size != Some(size)
                && send(
                    app,
                    Request::Resize {
                        name,
                        id,
                        rows: size.0,
                        cols: size.1,
                    },
                )
            {
                app.work_surface.terminal.size = Some(size);
            }
        }
    }
    #[cfg(any(not(unix), target_env = "ohos"))]
    {
        lines.push(Line::styled(
            app.tr(MessageId::TerminalDockUnsupported),
            muted,
        ));
        Paragraph::new(lines)
            .style(style)
            .render(area, frame.buffer_mut());
    }
    app.work_surface.visible_rows = usize::from(area.height);
    app.work_surface.total_rows = usize::from(area.height);
    app.work_surface.hitboxes.clear();
    app.work_surface.latest_rows.clear();
}

pub(super) fn handle_mouse(app: &mut App, mouse: MouseEvent) -> bool {
    if app.work_surface.panel != super::model::RailPanel::Terminal {
        return false;
    }
    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            super::interaction::claim_focus(app);
            #[cfg(all(unix, not(target_env = "ohos")))]
            if let Some(id) = app
                .work_surface
                .terminal
                .session_tabs
                .iter()
                .find(|(_, area)| area.contains((mouse.column, mouse.row).into()))
                .map(|(id, _)| id.clone())
            {
                let dock = &mut app.work_surface.terminal;
                dock.select(id);
            }
            app.needs_redraw = true;
        }
        MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
            #[cfg(all(unix, not(target_env = "ohos")))]
            {
                let dock = &mut app.work_surface.terminal;
                dock.scroll_by(mouse.kind == MouseEventKind::ScrollUp, 3);
                app.needs_redraw = true;
            }
        }
        _ => {}
    }
    true
}

#[cfg(all(test, unix, not(target_env = "ohos")))]
mod tests {
    use super::*;

    #[test]
    fn terminal_count_only_includes_non_exited_running_and_idle_ptys() {
        use terminal_session::DurableTerminalState::{
            Canceled, Failed, Idle, Reset, Running, StaleLost,
        };
        let info = |state, exit_code| TerminalSessionInfo {
            id: String::new(),
            name: String::new(),
            state,
            exit_code,
            updated_at: String::new(),
            last_activity: None,
        };
        let sessions = [
            info(Running, None),
            info(Idle, None),
            info(Canceled, None),
            info(Failed, None),
            info(Reset, None),
            info(StaleLost, None),
            info(Running, Some(1)),
            info(Idle, Some(0)),
        ];
        assert_eq!(count_active(&sessions), 2);
        assert_eq!(count_active(&[]), 0);
    }

    #[test]
    fn closed_panel_counts_refresh_without_opening_and_ignore_a_previous_owner() {
        use crate::tui::test_support::{test_app_with_options, test_tui_options};
        let mut app = test_app_with_options(test_tui_options("."));
        app.work_surface.placement = super::super::WorkSurfacePlacement::Top;
        app.work_surface.panel = RailPanel::Tasks;
        app.work_surface.explicit_view = false;
        app.set_current_session_id(Some("current".into()));
        let (tx, rx) = mpsc::sync_channel(1);
        app.work_surface.terminal.workspace = app.workspace.clone();
        app.work_surface.terminal.live = LiveTerminals {
            owner: "current".into(),
            count: 1,
            pending: Some(rx),
            checked: Some(Instant::now()),
        };
        app.needs_redraw = false;
        poll(&mut app);
        assert_eq!(live_count(&app), 1);
        assert!(!app.needs_redraw);
        tx.send(2).unwrap();
        poll(&mut app);
        assert_eq!(live_count(&app), 2);
        assert!(app.needs_redraw);
        assert!(!app.work_surface.explicit_view);
        assert!(app.work_surface.terminal.worker.is_none());
        let original_workspace = app.workspace.clone();
        app.workspace.push("another");
        assert_eq!(live_count(&app), 0);
        app.workspace = original_workspace;
        let (stale, pending) = mpsc::sync_channel(1);
        app.work_surface.terminal.live.pending = Some(pending);
        stale.send(3).unwrap();
        app.set_current_session_id(Some("different".into()));
        assert_eq!(live_count(&app), 0);
        poll(&mut app);
        assert_eq!(live_count(&app), 0);
        assert!(app.work_surface.terminal.live.pending.is_none());
    }

    #[tokio::test]
    async fn closed_panel_requests_only_a_single_count_and_respects_off() {
        use crate::tui::test_support::{test_app_with_options, test_tui_options};
        let mut app = test_app_with_options(test_tui_options("."));
        app.work_surface.panel = RailPanel::Tasks;
        app.work_surface.explicit_view = false;
        app.set_current_session_id(Some("empty-session".into()));
        app.work_surface.placement = super::super::WorkSurfacePlacement::Off;
        poll(&mut app);
        assert!(app.work_surface.terminal.live.pending.is_none());
        app.work_surface.placement = super::super::WorkSurfacePlacement::Top;
        poll(&mut app);
        assert!(app.work_surface.terminal.live.pending.is_some());
        assert!(app.work_surface.terminal.worker.is_none());
        let checked = app.work_surface.terminal.live.checked;
        poll(&mut app);
        assert_eq!(app.work_surface.terminal.live.checked, checked);
        assert_eq!(live_count(&app), 0);
    }

    fn chunk(offset: u64, bytes: &[u8]) -> terminal_session::OutputChunk {
        let end = offset + bytes.len() as u64;
        terminal_session::OutputChunk {
            bytes: bytes.to_vec(),
            offset,
            next_cursor: end,
            total: end,
            dropped: 0,
            gap: false,
        }
    }

    #[test]
    fn pty_overwrites_progress_restores_the_shell_and_clips_to_its_pane() {
        use ratatui::{buffer::Buffer, style::Color};
        let mut screen = PtyScreen::new("one".into(), (3, 18));
        screen.apply(chunk(
            0,
            b"Progress 10%\rProgress 99%\x1b[2;1H\x1b[32mReady\x1b[0m",
        ));
        screen.apply(chunk(screen.next, b"\x1b[?1049h\x1b[HAlternate"));
        assert!(screen.parser.screen().alternate_screen());
        assert_eq!(screen.parser.screen().contents(), "Alternate");
        screen.apply(chunk(screen.next, b"\x1b[?1049l\x1b[2;3HX"));
        assert!(!screen.parser.screen().alternate_screen());
        assert_eq!(screen.parser.screen().contents(), "Progress 99%\nReXdy");
        let area = Rect::new(3, 1, 18, 3);
        let mut buffer = Buffer::empty(Rect::new(0, 0, 24, 5));
        for cell in &mut buffer.content {
            cell.set_symbol("|");
        }
        screen.render(area, &mut buffer, Style::default().bg(Color::Blue), false);
        assert_eq!(buffer[(3, 2)].fg, Color::Indexed(2));
        assert_eq!(buffer[(3, 2)].bg, Color::Blue);
        assert_eq!(buffer[(5, 2)].symbol(), "X");
        for (x, y) in [(2, 1), (21, 1), (3, 0), (3, 4)] {
            assert_eq!(buffer[(x, y)].symbol(), "|");
        }
    }

    #[test]
    fn overlapping_snapshots_keep_split_text_and_discard_osc_without_host_actions() {
        let mut screen = PtyScreen::new("one".into(), (4, 30));
        screen.apply(chunk(0, b"a\xc3"));
        screen.apply(chunk(1, b"\xc3\xa9\x1b"));
        screen.apply(chunk(2, b"\xa9\x1b"));
        screen.apply(chunk(screen.next, b"]52;c;"));
        for _ in 0..12 {
            screen.apply(chunk(screen.next, &[b'x'; 16384]));
        }
        screen.apply(chunk(screen.next, b"\x07b\x1b[6n\x1b]2;private\x1b"));
        screen.apply(chunk(screen.next, b"\\c"));
        assert_eq!(screen.parser.screen().contents(), "aébc");
        let offset = screen.next + 400;
        screen.apply(chunk(offset, b"new"));
        assert_eq!(screen.omitted, 400);
        assert_eq!(screen.parser.screen().contents(), "new");
    }

    #[test]
    fn tab_incarnations_resize_and_scroll_independently() {
        let mut dock = TerminalDock::default();
        dock.select("old".into());
        dock.screen_at_size("old", (3, 20))
            .apply(chunk(0, b"one\r\ntwo\r\nthree\r\nfour\r\nfive"));
        dock.scroll_by(true, 1);
        let screen = dock.screen_at_size("old", (3, 20));
        let anchored = screen.parser.screen().contents();
        screen.apply(chunk(screen.next, b"\r\nsix"));
        assert_eq!(screen.parser.screen().contents(), anchored);
        dock.select("replacement".into());
        assert!(
            dock.screen_at_size("replacement", (4, 22))
                .parser
                .screen()
                .contents()
                .is_empty()
        );
        dock.select("old".into());
        let screen = dock.screen_at_size("old", (4, 22));
        assert_eq!(screen.parser.screen().size(), (4, 22));
        assert_eq!(screen.parser.screen().scrollback(), 0);
        assert!(screen.parser.screen().contents().contains("six"));
    }

    #[test]
    fn clipped_command_label_keeps_whole_clusters_and_ends_with_ellipsis() {
        let family = "👨‍👩‍👧‍👦";
        let command = family.repeat(40);
        let label = clipped_command_label(&command);
        assert_eq!(label, format!("{}…", family.repeat(32)));
        assert_eq!(clipped_command_label("cargo test"), "cargo test");
    }
}
