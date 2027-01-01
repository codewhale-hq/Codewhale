use std::borrow::Cow;
use std::time::{Duration, Instant};

use codewhale_command_contract::elapsed::format_elapsed_secs;
use codewhale_localization::MessageId;
use codewhale_ratatui::color::mix_oklab;
use codewhale_ratatui::{
    LiveLine, MessageBox, MotionMode, Paint, PierFacts, PierState, PierView, Plane, Role, Theme,
    WorkKind,
};
use ratatui::{
    buffer::Buffer,
    layout::{Rect, Size},
    style::{Color, Style},
    widgets::{Clear, Widget},
};

use super::app::App;
use super::composer_chrome::Water;
use super::history::{HistoryCell, ToolCell, ToolStatus, TranscriptFold};
use super::tideline::{
    InspectDetail, InteractionAction, InteractionFocus, InteractionTarget, InteractionTargetId,
};
use super::underwater::{LiveActivity, LiveActivityKind, ShellPhase, exec_is_verification};
use super::views::ModalKind;
use super::widgets::tool_card::{ToolFamily, tool_family_for_name, tool_header_summary_for_name};

mod radiance;
pub(super) use radiance::illuminate;

const FINISHED: Duration = Duration::from_millis(2_600);
const OPENS: Duration = Duration::from_millis(240);
const RESTING_FRAME: Duration = Duration::from_millis(125);
const TRAVEL_FRAME: Duration = Duration::from_millis(33);
const MAX_WATER_READINGS: usize = 1_024;

#[derive(Debug, Default)]
pub(crate) struct ShoreView {
    pub(crate) water: PierState,
    pub(crate) view: Option<PierView>,
    pub(crate) compaction_started: bool,
    words: Option<LiveLine<'static>>,
    work: Option<WorkKind>,
    size: Size,
    hidden: bool,
    radiance: radiance::Radiance,
    pub(crate) away: bool,
    pub(crate) quiet: bool,
    pub(crate) cramped: bool,
    skipped: Duration,
    born: Option<Instant>,
    working: Option<String>,
    waits_since: Option<Instant>,
    pub(crate) asks: bool,
    finished: Option<(Instant, String)>,
    opened: Option<Instant>,
    animates: bool,
    open: bool,
    pub(crate) pool: Option<Rect>,
    facts: PierFacts,
    clock: Duration,
    motion: MotionMode,
    reading_session: Option<String>,
    restored_tail: Option<(usize, chrono::DateTime<chrono::Utc>)>,
    readings: Vec<Reading>,
}

#[derive(Clone, Copy, Debug)]
struct Reading {
    cell: usize,
    at: chrono::DateTime<chrono::Utc>,
    depth: f32,
}

impl ShoreView {
    pub(crate) fn rows(&self) -> u16 {
        match self.size.height {
            _ if self.hidden => 0,
            0..=9 => 0,
            _ if self.roomy() => 4,
            18.. if self.words.is_some() => 3,
            14.. if self.words.is_some() => 2,
            _ => 1,
        }
    }

    pub(crate) fn inset_rows(&self) -> u16 {
        match self.size.height {
            22.. if self.size.width >= 40 => 2,
            17.. => 1,
            _ => 0,
        }
    }

    pub(crate) fn roomy(&self) -> bool {
        PierView::new(Rect::new(0, 0, self.size.width, self.size.height), 6)
            .seat()
            .is_some()
    }

    pub(crate) fn says_work(&self) -> bool {
        self.words.is_some() && self.rows() > 0
    }

    pub(crate) fn counts_agents(&self) -> bool {
        self.work == Some(WorkKind::Delegating)
    }

    pub(crate) fn moves(&self) -> bool {
        let Some(view) = self.view else {
            return false;
        };
        if self.radiance.moving() && !self.away {
            return true;
        }
        if self.water.next_frame().is_none() {
            return false;
        }
        if self.rests() {
            !self.quiet && self.rows() > 0
        } else {
            self.rows() > 0 || view.area.height >= 10
        }
    }

    fn rests(&self) -> bool {
        self.work.is_none()
            && self
                .water
                .next_frame()
                .is_none_or(|frame| frame >= RESTING_FRAME)
    }

    pub(crate) fn travels(&self) -> bool {
        self.moves()
            && self
                .water
                .next_frame()
                .is_some_and(|frame| frame <= TRAVEL_FRAME)
    }

    pub(crate) fn wildlife(&self) -> Option<(Duration, f32)> {
        if self.hidden || self.away || self.asks || !self.animates || !self.facts.open {
            return None;
        }
        Some((self.clock, self.facts.context.unwrap_or_default()))
    }

    pub(crate) fn interval(&self) -> u64 {
        if self.radiance.moving() {
            return 40;
        }
        self.water
            .next_frame()
            .unwrap_or(Duration::from_millis(33))
            .as_millis() as u64
    }

    pub(crate) fn opened(&self) -> f32 {
        through(self.opened.filter(|_| self.animates), OPENS)
    }

    pub(crate) fn breath(&self) -> f32 {
        self.finished
            .as_ref()
            .filter(|_| self.animates)
            .map_or(0.0, |(since, _)| {
                let gone = since.elapsed().as_secs_f32() / FINISHED.as_secs_f32();
                (gone.min(1.0) * std::f32::consts::PI).sin()
            })
    }

    fn update(&mut self, app: &App, size: Size, hidden: bool) {
        let alive = self.born.get_or_insert_with(Instant::now).elapsed();
        if self.quiet && self.rests() || self.away && !self.travels() {
            self.skipped = alive.saturating_sub(self.clock);
        }
        let now = alive.saturating_sub(self.skipped);
        let motion = MotionMode::from_settings(app.low_motion, app.fancy_animations);
        let phase = ShellPhase::from_app(app);
        self.size = size;
        self.hidden =
            hidden || app.launch.visible || !super::widgets::composer_enclosure_enabled(app);
        self.animates = motion.animates();
        self.opened = if app.view_stack.is_empty() {
            None
        } else {
            Some(self.opened.unwrap_or_else(Instant::now))
        };
        let clock = app
            .turn_started_at
            .map(|started| format_elapsed_secs(started.elapsed().as_secs()));
        let running = matches!(phase, ShellPhase::Working | ShellPhase::Verifying);
        if running {
            self.working = Some(clock.clone().unwrap_or_default());
            self.finished = None;
        } else if phase != ShellPhase::Waiting
            && phase != ShellPhase::Approval
            && let Some(took) = self.working.take()
            && app.runtime_turn_status.as_deref() == Some("completed")
        {
            self.finished = Some((Instant::now(), took));
        }
        self.finished = self
            .finished
            .take()
            .filter(|(since, _)| since.elapsed() < FINISHED);
        let doing = Doing::now(app, phase);
        let waits = matches!(phase, ShellPhase::Waiting | ShellPhase::Approval);
        self.waits_since = waits.then(|| self.waits_since.unwrap_or_else(Instant::now));
        let clock = match self.waits_since {
            None => clock,
            Some(since) => Some(format_elapsed_secs(since.elapsed().as_secs())),
        };
        let (work, words) = match (doing, &self.finished) {
            (Some(doing), _) => {
                let verb = if doing.target.is_empty() {
                    doing.verb
                } else {
                    format!("{}  {}", doing.verb, doing.target).into()
                };
                (
                    Some(doing.kind),
                    Some(
                        LiveLine::new(verb)
                            .took(doing.elapsed.or(clock).unwrap_or_default())
                            .waits(waits),
                    ),
                )
            }
            (None, Some((_, took))) => (
                Some(WorkKind::Done),
                Some(LiveLine::new(app.tr(MessageId::OneSeaFinished)).took(took.clone())),
            ),
            (None, None) => (None, None),
        };
        let compacting = std::mem::take(&mut self.compaction_started) || app.is_compacting;
        let open = !app.launch.visible
            && (app.is_loading
                || !app.history.is_empty()
                || !app.api_messages.is_empty()
                || app.active_cell.is_some()
                || compacting);
        self.work = if compacting {
            Some(WorkKind::Compacting)
        } else {
            work
        };
        let context =
            super::ui::context_usage_snapshot(app).map(|(_, _, percent)| (percent / 100.0) as f32);
        let another =
            self.reading_session.is_some() && self.reading_session != app.current_session_id;
        if another || app.virtual_cell_count() == 0 {
            self.readings.clear();
            self.restored_tail = None;
        }
        if self.restored_tail.is_some() && self.restored_tail != depths::tail(app) {
            self.restored_tail = None;
        }
        self.reading_session.clone_from(&app.current_session_id);
        // The transcript maps rendered rows to zero-based virtual cells.
        if self.restored_tail.is_none()
            && let (Some(cell), Some(context)) = (app.virtual_cell_count().checked_sub(1), context)
        {
            self.remember_context(
                cell,
                context,
                app.api_message_stamps
                    .last()
                    .copied()
                    .unwrap_or_else(chrono::Utc::now),
            );
        }
        let glowing = self.animates
            && !self.away
            && !hidden
            && app.view_stack.is_empty()
            && super::widgets::composer_enclosure_enabled(app)
            && app.motion_policy().allows_decorative()
            && app.theme_id == codewhale_palette::ThemeId::Underwater
            && !app.attention_hold_active();
        self.radiance.observe(app, glowing, Instant::now());
        let facts = PierFacts {
            open,
            work: self
                .radiance
                .shape(self.facts.work, self.work, now, glowing),
            context,
            reading: water_reading(app, &self.readings),
        };
        let jumped = facts.reading.is_some() && facts.reading != self.facts.reading;
        self.facts = facts;
        self.clock = now;
        self.motion = motion;
        self.water.tick(now, facts, motion);
        if jumped
            || (open && !self.open && !app.is_loading && !compacting && app.active_cell.is_none())
        {
            // Returning to an existing conversation needs no entrance animation.
            self.water.settle();
        }
        self.open = open;
        let words_motion = if self.away { MotionMode::Still } else { motion };
        self.words = words.map(|line| line.clock(now, words_motion));
    }

    fn remember_context(&mut self, cell: usize, depth: f32, at: chrono::DateTime<chrono::Utc>) {
        self.readings
            .truncate(self.readings.partition_point(|known| known.cell <= cell));
        if let Some(last) = self.readings.last_mut() {
            if (last.depth - depth).abs() < 0.004 {
                return;
            }
            if last.cell == cell {
                *last = Reading { cell, at, depth };
                return;
            }
        }
        self.readings.push(Reading { cell, at, depth });
        if self.readings.len() > MAX_WATER_READINGS {
            self.readings.remove(0);
        }
    }
}

fn water_reading(app: &App, readings: &[Reading]) -> Option<f32> {
    if app.viewport.transcript_scroll.is_at_tail() || app.launch.visible {
        return None;
    }
    let rendered = app
        .viewport
        .transcript_cache
        .line_meta()
        .iter()
        .skip(app.viewport.last_transcript_top)
        .take(
            app.viewport
                .last_transcript_area
                .map_or(1, |area| usize::from(area.height)),
        )
        .find_map(|meta| meta.cell_line());
    // PierState treats None as live context. Keep unsampled scrollback at
    // the surface when a session was restored or older samples were evicted.
    let Some((rendered, _)) = rendered else {
        return Some(0.0);
    };
    let cell = app.original_cell_index_for_rendered(rendered);
    let end = readings.partition_point(|reading| reading.cell <= cell);
    Some(readings[..end].last().map_or(0.0, |reading| reading.depth))
}

/// Feed the water the context depth of the row now at the top of scrollback.
pub(crate) fn refresh_reading(app: &mut App) {
    let reading = water_reading(app, &app.shore.readings);
    if app.shore.facts.reading == reading {
        return;
    }
    let view = &mut app.shore;
    view.facts.reading = reading;
    view.water.tick(view.clock, view.facts, view.motion);
    if reading.is_some() {
        view.water.settle();
    }
}

fn through(since: Option<Instant>, takes: Duration) -> f32 {
    since.map_or(1.0, |since| {
        let gone = (since.elapsed().as_secs_f32() / takes.as_secs_f32()).min(1.0);
        1.0 - (1.0 - gone).powi(3)
    })
}

#[derive(Clone, Debug)]
struct Doing {
    kind: WorkKind,
    verb: Cow<'static, str>,
    target: String,
    elapsed: Option<String>,
}

impl Doing {
    fn now(app: &App, phase: ShellPhase) -> Option<Self> {
        let pod = super::subagent_routing::running_agent_count(app);
        let say = |kind, verb, target: String| {
            Some(Self {
                kind,
                verb,
                target,
                elapsed: None,
            })
        };
        match phase {
            ShellPhase::Waiting | ShellPhase::Approval => {
                let (kind, id) = match app.view_stack.top_kind() {
                    Some(ModalKind::Approval | ModalKind::Elevation) => {
                        (WorkKind::Approving, MessageId::OneSeaWaitingApproval)
                    }
                    Some(ModalKind::UserInput) => {
                        (WorkKind::Asking, MessageId::OneSeaWaitingAnswer)
                    }
                    _ => (WorkKind::Asking, MessageId::WhaleStateWaiting),
                };
                return say(kind, app.tr(id), String::new());
            }
            ShellPhase::Working | ShellPhase::Verifying => {}
            _ => return None,
        }
        let activity = LiveActivity::from_app(app).kind();
        if let Some(id) = match activity {
            LiveActivityKind::Compacting => Some(MessageId::ContextManualCompacting),
            LiveActivityKind::AutoCompacting => Some(MessageId::ContextAutoCompacting),
            _ => None,
        } {
            return say(WorkKind::Compacting, app.tr(id), String::new());
        }
        if let Some(tool) = running_tool(app)
            && tool.kind != WorkKind::Delegating
        {
            return Some(tool);
        }
        if live_thinking(app) {
            return say(
                WorkKind::Thinking,
                app.tr(MessageId::WhaleStateThinking),
                String::new(),
            );
        }
        if app.streaming_message_index.is_some() {
            return say(
                WorkKind::Writing,
                app.tr(MessageId::OneSeaWriting),
                String::new(),
            );
        }
        if pod > 0 {
            let words = if pod == 1 {
                app.tr(MessageId::OneSeaWithAgent)
            } else {
                app.tr(MessageId::OneSeaWithAgents)
                    .replace("{count}", &pod.to_string())
                    .into()
            };
            return say(WorkKind::Delegating, words, String::new());
        }
        let waits = super::model_wait::elapsed(app)
            .is_some_and(|waited| waited >= super::model_wait::SHOW_AFTER);
        let id = if waits {
            MessageId::OneSeaWaitingModel
        } else {
            MessageId::WhaleStateWorking
        };
        say(WorkKind::Working, app.tr(id), String::new())
    }
}

fn verb(app: &App, kind: WorkKind) -> Cow<'static, str> {
    app.tr(match kind {
        WorkKind::Reading => MessageId::OneSeaReadingFiles,
        WorkKind::Searching => MessageId::OneSeaSearchingCode,
        WorkKind::Looking => MessageId::OneSeaSearchingWeb,
        WorkKind::Browsing => MessageId::OneSeaReadingPage,
        WorkKind::Editing => MessageId::OneSeaEditingFiles,
        WorkKind::Testing => MessageId::OneSeaRunningChecks,
        WorkKind::Running => MessageId::OneSeaRunningCommand,
        WorkKind::Planning => MessageId::OneSeaPlanning,
        _ => MessageId::OneSeaUsingTool,
    })
}

fn live_thinking(app: &App) -> bool {
    app.streaming_thinking_active_entry
        .and_then(|index| app.active_cell.as_ref()?.entries().get(index))
        .is_some_and(|cell| {
            matches!(
                cell,
                HistoryCell::Thinking {
                    streaming: true,
                    ..
                }
            )
        })
}

fn shows_thinking(app: &App) -> bool {
    app.show_thinking && live_thinking(app)
}

fn leading_sleep(command: &str) -> Option<String> {
    let rest = command.trim_start().strip_prefix("sleep")?;
    if !rest.starts_with([' ', '\t']) {
        return None;
    }
    let seconds = rest
        .trim_start_matches([' ', '\t'])
        .split([' ', '\t', '\r', '\n', ';', '&', '|'])
        .next()?;
    let seconds = seconds.strip_suffix('s').unwrap_or(seconds);
    let seconds: u32 = seconds.parse().ok()?;
    Some(format!("sleep {seconds}s"))
}

fn running_tool(app: &App) -> Option<Doing> {
    let active = |status: ToolStatus| status.is_active();
    let entries = app.active_cell.as_ref()?.entries();
    entries.iter().rev().find_map(|cell| {
        let HistoryCell::Tool(tool) = cell else {
            return None;
        };
        if cell.waits_for_answer() {
            return None;
        }
        let found = match tool {
            ToolCell::Exec(cell) if active(cell.status) => {
                let kind = if exec_is_verification(&cell.command) {
                    WorkKind::Testing
                } else {
                    WorkKind::Running
                };
                let first = |text: &str| {
                    let line = text.lines().map(str::trim).find(|line| !line.is_empty());
                    line.map(str::to_owned)
                };
                let sleep = leading_sleep(&cell.command);
                let kind = if sleep.is_some() {
                    WorkKind::Running
                } else {
                    kind
                };
                let target = sleep
                    .or_else(|| cell.description.as_deref().and_then(first))
                    .or_else(|| first(&cell.command))
                    .unwrap_or_default();
                let elapsed = cell
                    .started_at
                    .map(|start| format_elapsed_secs(start.elapsed().as_secs()))
                    .unwrap_or_default();
                return Some(Doing {
                    kind,
                    verb: verb(app, kind),
                    target,
                    elapsed: Some(elapsed),
                });
            }
            ToolCell::Exploring(cell) => {
                let entry = cell.entries.iter().rev().find(|e| active(e.status))?;
                let kind = if entry.search {
                    WorkKind::Searching
                } else {
                    WorkKind::Reading
                };
                let target = super::history::step::target(&entry.label, app.ui_locale);
                (kind, target.to_owned())
            }
            ToolCell::PatchSummary(cell) if active(cell.status) => {
                (WorkKind::Editing, cell.path.clone())
            }
            ToolCell::WebSearch(cell) if active(cell.status) => {
                (WorkKind::Looking, cell.query.clone())
            }
            ToolCell::PlanUpdate(cell) if active(cell.status) => {
                (WorkKind::Planning, String::new())
            }
            ToolCell::Mcp(cell) if active(cell.status) => (WorkKind::Connecting, cell.tool.clone()),
            ToolCell::Generic(cell) if active(cell.status) => {
                let kind = match tool_family_for_name(&cell.name) {
                    _ if cell.name == "workflow" => WorkKind::Delegating,
                    _ if tool.is_durable_work_receipt() => WorkKind::Planning,
                    ToolFamily::Read => WorkKind::Reading,
                    ToolFamily::Patch => WorkKind::Editing,
                    ToolFamily::Run => WorkKind::Running,
                    ToolFamily::Verify => WorkKind::Testing,
                    ToolFamily::Find if cell.name == "web_search" => WorkKind::Looking,
                    ToolFamily::Find if cell.name == "fetch_url" => WorkKind::Browsing,
                    ToolFamily::Find => WorkKind::Searching,
                    ToolFamily::Delegate | ToolFamily::Fanout | ToolFamily::Rlm => {
                        WorkKind::Delegating
                    }
                    ToolFamily::Think | ToolFamily::Generic => WorkKind::Connecting,
                };
                let target = if kind == WorkKind::Planning {
                    String::new()
                } else {
                    tool_header_summary_for_name(&cell.name, cell.input_summary.as_deref())
                        .unwrap_or_default()
                };
                (kind, target)
            }
            other if other.status().is_some_and(active) => (WorkKind::Connecting, String::new()),
            _ => return None,
        };
        let (kind, target) = found;
        Some(Doing {
            kind,
            verb: verb(app, kind),
            target,
            elapsed: None,
        })
    })
}

pub(crate) fn tick(app: &mut App, size: Size, hidden: bool) {
    let mut view = std::mem::take(&mut app.shore);
    view.update(app, size, hidden);
    let asks = app.view_stack.top_kind() == Some(ModalKind::UserInput);
    let turned = std::mem::replace(&mut view.asks, asks) != asks;
    app.shore = view;
    if turned && let Some(active) = app.active_cell.as_mut() {
        for entry in 0..active.entries().len() {
            if active.entries()[entry].waits_for_answer() {
                active.bump_entry_revision(entry);
            }
        }
        app.bump_active_cell_revision();
    }
}

fn thinking_is_open(app: &App) -> bool {
    let entry = app.streaming_thinking_active_entry.unwrap_or_default();
    match app.cell_folds.get(&(app.history.len() + entry)) {
        Some(TranscriptFold::Expanded) => true,
        Some(TranscriptFold::Collapsed) => false,
        None => app.verbose_transcript || app.thinking_default_expanded,
    }
}

pub(crate) fn takes_space(app: &App) -> bool {
    app.shore.says_work() && shows_thinking(app) && !app.viewport.transcript_selection.is_active()
}

pub(crate) fn toggle_thinking(app: &mut App) {
    let Some(entry) = app.streaming_thinking_active_entry else {
        return;
    };
    let index = app.history.len() + entry;
    let fold = if thinking_is_open(app) {
        TranscriptFold::Collapsed
    } else {
        TranscriptFold::Expanded
    };
    app.cell_folds.insert(index, fold);
    if let Some(active) = app.active_cell.as_mut() {
        active.bump_entry_revision(entry);
    }
    app.bump_active_cell_revision();
}

pub(super) fn register(app: &mut App, shore: Rect) {
    if !shows_thinking(app) || !app.shore.says_work() || shore.height < 2 {
        return;
    }
    let live = live_rect(app, shore);
    app.viewport
        .interaction_targets
        .register(InteractionTarget {
            id: InteractionTargetId::LIVE_THINKING,
            area: live,
            focus: InteractionFocus::Direct,
            keyboard_action: None,
            mouse_action: Some(InteractionAction::OpenThinking),
            inspect_detail: InspectDetail::Thinking,
        });
}

fn live_rect(app: &App, shore: Rect) -> Rect {
    if let Some(mut line) = app
        .shore
        .view
        .filter(|view| view.seat().is_some())
        .map(|view| view.live())
        && !shore.is_empty()
    {
        // A short chat may lend unused rows to the whale, never to a label.
        line.y = line.y.max(shore.y);
        if !line.intersection(shore).is_empty() {
            return line.intersection(shore);
        }
    }
    let gap = if shore.width > 16 { 2 } else { 0 };
    Rect::new(
        shore.x + gap,
        shore.y + shore.height.saturating_sub(1) / 2,
        shore.width - 2 * gap,
        shore.height.min(1),
    )
}

pub(super) fn paint(app: &App, water: &Water, buf: &mut Buffer) {
    let theme = super::ocean::frame_theme(app);
    let shore = water.shore;
    if shore.is_empty() {
        let ground = theme.fg(Role::Foreground).patch(theme.plane(Plane::Yours));
        buf.set_style(water.pool.intersection(buf.area), ground);
    } else if !water.pool.is_empty() {
        let ledge = Rect {
            y: water.pool.y - 1,
            height: water.pool.height + 1,
            ..water.pool
        };
        MessageBox::new("").draw(ledge, buf, &theme);
    }
    if let Some(line) = &app.shore.words
        && app.shore.says_work()
        && (!app.shore.asks || water.pool.is_empty())
    {
        line.paint(live_rect(app, shore), buf, &theme);
    }
}

pub(super) fn raise(app: &App, shore: Rect, buf: &mut Buffer) {
    Clear.render(shore, buf);
    buf.set_style(shore, Style::default().bg(app.ui_theme.surface_bg));
    let water = Water {
        shore,
        pool: Rect::default(),
        text: Rect::default(),
        foot: None,
    };
    paint(app, &water, buf);
}

pub(super) fn soak(request: Rect, pool: Rect, buf: &mut Buffer) {
    let request = request.intersection(buf.area);
    for at in request.positions() {
        let water = buf.cell((at.x, pool.y)).map(|cell| cell.bg);
        if let Some(water) = water
            && buf[at].bg == codewhale_palette::WHALE_BG
        {
            buf[at].set_bg(water);
        }
    }
}

pub(crate) fn rise(area: Rect, head: u16, words: &str, aside: &str, buf: &mut Buffer) {
    let theme = super::ocean::modal_theme();
    let area = area.intersection(buf.area);
    Clear.render(area, buf);
    buf.set_style(
        area,
        theme.fg(Role::Foreground).patch(theme.bg(Role::Background)),
    );
    let inset = 2.min(area.width / 2);
    LiveLine::new(words).took(aside).waits(true).paint(
        Rect::new(
            area.x + inset,
            area.y,
            area.width - 2 * inset,
            head.min(area.height).min(1),
        ),
        buf,
        &theme,
    );
}

pub(crate) fn choose(rows: Rect, buf: &mut Buffer, theme: &Theme) {
    let rows = rows.intersection(buf.area);
    let water = |x: u16, y: u16| {
        let ground = buf_ground(buf, (rows.right().saturating_sub(1), y))?;
        let far = f32::from(x - rows.x) / f32::from(rows.width.max(1));
        lit(ground, 0.62 * (1.0 - far).powf(0.7), theme)
    };
    let lit: Vec<_> = rows.positions().map(|at| (at, water(at.x, at.y))).collect();
    for (at, ground) in lit {
        if let Some(ground) = ground {
            buf[at].set_bg(ground);
        }
    }
}

pub(crate) fn lit(ground: Color, amount: f32, theme: &Theme) -> Option<Color> {
    match (ground, theme.color(Role::Selected)) {
        (Color::Rgb(..), Some(light @ Color::Rgb(..))) => Some(mix_oklab(ground, light, amount)),
        _ => None,
    }
}

fn buf_ground(buf: &Buffer, at: (u16, u16)) -> Option<Color> {
    buf.cell(at).map(|cell| cell.bg)
}

pub(crate) mod depths;
#[cfg(test)]
mod tests;

#[cfg(test)]
impl ShoreView {
    pub(crate) fn set_animation_elapsed(&mut self, elapsed: Duration) {
        self.born = Some(Instant::now() - elapsed);
        self.skipped = Duration::ZERO;
    }
}
