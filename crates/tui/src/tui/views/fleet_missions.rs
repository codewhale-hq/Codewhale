mod history;
mod project;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::time::Instant;

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Paragraph, Widget, Wrap},
};
use tokio::sync::oneshot;

use super::{
    ActionHint, ModalKind, ModalView, SurfaceFrame, ViewAction, ViewEvent, centered_modal_area,
    render_modal_footer, render_rounded_modal,
};
use crate::tui::app::LiveFleetBoardState;
use codewhale_command_contract::fleet_lane::{FleetReview, FleetReviewKind};
use codewhale_engine::fleet::ledger::FleetLedger;
use codewhale_engine::tools::subagent::{
    FleetBoardMemberCursor, FleetBoardMemberState, FleetBoardPost, FleetBoardPostKind,
    board::normalize_member_key,
};
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_palette as palette;
use codewhale_protocol::fleet::FleetRunStatus;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FleetBoardTab {
    Overview,
    Board,
    Project,
    Missions,
}

impl FleetBoardTab {
    fn next(self) -> Self {
        match self {
            Self::Overview => Self::Board,
            Self::Board => Self::Missions,
            Self::Missions => Self::Project,
            Self::Project => Self::Overview,
        }
    }

    fn prev(self) -> Self {
        match self {
            Self::Overview => Self::Project,
            Self::Project => Self::Missions,
            Self::Board => Self::Overview,
            Self::Missions => Self::Board,
        }
    }
}

struct Mission {
    id: String,
    name: String,
    status: FleetRunStatus,
    summary: String,
    tasks: Vec<crate::fleet_results::TaskRow>,
}

enum MissionResult {
    Text(String),
    Session(String),
}

#[derive(Clone, Copy)]
enum MissionRow {
    Mission(usize),
    Task(usize),
}

fn label(text: &str) -> String {
    text.chars()
        .filter(|ch| !ch.is_control())
        .take(160)
        .collect()
}

fn board_text(line: &str) -> String {
    line.replace('\t', "    ")
        .chars()
        .filter(|ch| !ch.is_control())
        .collect()
}

fn is_open(status: &FleetRunStatus) -> bool {
    matches!(
        status,
        FleetRunStatus::Pending
            | FleetRunStatus::Queued
            | FleetRunStatus::Running
            | FleetRunStatus::Paused
    )
}

fn missions(
    workspace: &Path,
    locale: Locale,
    pinned: Option<&str>,
) -> anyhow::Result<Vec<Mission>> {
    let state = FleetLedger::inspect_existing_state(workspace)?;
    let mut runs: Vec<_> = state
        .runs
        .values()
        .filter(|run| pinned.is_none_or(|id| id == run.id.0))
        .collect();
    if pinned.is_some() && runs.is_empty() {
        anyhow::bail!("{}", tr(locale, MessageId::FleetResultMissing));
    }
    let status = |run: &codewhale_protocol::fleet::FleetRun| {
        state
            .run_status_overrides
            .get(&run.id.0)
            .unwrap_or(&run.status)
            .clone()
    };
    runs.sort_by_key(|&run| {
        let active = is_open(&status(run));
        (!active, std::cmp::Reverse(&run.created_at), &run.id.0)
    });
    if runs.len() > 1
        && let Some(saved) = crate::fleet_results::selected_run(workspace).ok().flatten()
        && let Some(index) = runs.iter().position(|row| row.id.0 == saved)
    {
        runs[..=index].rotate_right(1);
    }
    Ok(runs
        .into_iter()
        .take(100)
        .map(|run| {
            let (summary, tasks) = crate::fleet_results::task_rows(&state, run, locale);
            Mission {
                id: run.id.0.clone(),
                name: label(&run.name),
                status: status(run),
                summary,
                tasks,
            }
        })
        .collect())
}

fn member_state_badge(
    member: &FleetBoardMemberCursor,
    locale: Locale,
) -> (String, ratatui::style::Color) {
    let (glyph, id, color) = match member.state {
        FleetBoardMemberState::Working => ("●", MessageId::PhaseWorking, palette::WHALE_ACTION),
        FleetBoardMemberState::Waiting => (
            "◐",
            match member.parked_on.as_deref() {
                Some("@mentions") => MessageId::FleetMemberWaitingMention,
                Some("board") => MessageId::FleetMemberWaitingBoard,
                _ => MessageId::WorkflowStatusWaiting,
            },
            palette::TEXT_MUTED,
        ),
        FleetBoardMemberState::Done => (
            "✓",
            MessageId::AgentStatusCompleted,
            palette::STATUS_SUCCESS,
        ),
        FleetBoardMemberState::Stopped => {
            ("■", MessageId::WorkflowLineStopped, palette::STATUS_WARNING)
        }
        FleetBoardMemberState::Failed => (
            codewhale_tui_kit::glyphs::FAILED,
            MessageId::PhaseFailed,
            palette::STATUS_ERROR,
        ),
        FleetBoardMemberState::Killed => (
            "×",
            MessageId::BackgroundOutcomeKilled,
            palette::STATUS_ERROR,
        ),
    };
    (format!("{glyph} {}", tr(locale, id)), color)
}

pub(crate) struct FleetMissionsView {
    workspace: PathBuf,
    locale: Locale,
    live_board: LiveFleetBoardState,
    fleet_mode_active: bool,
    tab: FleetBoardTab,
    overview_selected: usize,
    armed_stop: Option<String>,
    project: project::Project,
    board_scroll: Option<usize>,
    board_max: std::cell::Cell<usize>,
    board_filter: Option<String>,
    missions: Vec<Mission>,
    selected: usize,
    task: Option<usize>,
    hitboxes: RefCell<Vec<(Rect, MissionRow)>>,
    tab_hitboxes: RefCell<Vec<(Rect, FleetBoardTab)>>,
    board_post_hitboxes: RefCell<Vec<(Rect, u64)>>,
    project_body: std::cell::Cell<Option<(u16, usize)>>,
    pinned: Option<String>,
    polling: Option<(Instant, Instant)>,
    pending: Option<oneshot::Receiver<anyhow::Result<Vec<Mission>>>>,
    history: Option<Box<history::History>>,
    pending_board: Option<(String, oneshot::Receiver<anyhow::Result<MissionResult>>)>,
    error: Option<String>,
}

impl FleetMissionsView {
    pub(crate) fn new(
        workspace: PathBuf,
        locale: Locale,
        live_board: LiveFleetBoardState,
        fleet_mode_active: bool,
    ) -> Self {
        Self::with_mission(workspace, locale, live_board, fleet_mode_active, None)
    }

    pub(crate) fn with_mission(
        workspace: PathBuf,
        locale: Locale,
        live_board: LiveFleetBoardState,
        fleet_mode_active: bool,
        pinned: Option<String>,
    ) -> Self {
        let tab = if pinned.is_none() && (!live_board.is_empty() || fleet_mode_active) {
            FleetBoardTab::Overview
        } else {
            FleetBoardTab::Missions
        };
        let mut view = Self {
            workspace,
            locale,
            live_board,
            fleet_mode_active,
            tab,
            overview_selected: 0,
            armed_stop: None,
            project: project::Project::default(),
            board_scroll: None,
            board_max: std::cell::Cell::new(0),
            board_filter: None,
            missions: Vec::new(),
            selected: 0,
            task: None,
            hitboxes: RefCell::default(),
            tab_hitboxes: RefCell::default(),
            board_post_hitboxes: RefCell::default(),
            project_body: std::cell::Cell::new(None),
            polling: pinned
                .as_ref()
                .map(|_| (Instant::now(), Instant::now() + Duration::from_secs(60))),
            pinned,
            pending: None,
            history: None,
            pending_board: None,
            error: None,
        };
        view.refresh();
        view
    }

    pub(crate) fn sync_live_board(
        &mut self,
        live_board: LiveFleetBoardState,
        fleet_mode_active: bool,
    ) {
        self.live_board = live_board;
        self.fleet_mode_active = fleet_mode_active;
        let max_idx = self.overview_members().len().saturating_sub(1);
        if self.overview_selected > max_idx {
            self.overview_selected = max_idx;
        }
        if self.armed_stop.is_some() && self.armed_stop.as_deref() != self.stop_target() {
            self.armed_stop = None;
        }
    }

    fn stop_target(&self) -> Option<&str> {
        let member = self
            .overview_members()
            .get(self.overview_selected)
            .copied()?;
        if !matches!(
            member.state,
            FleetBoardMemberState::Working | FleetBoardMemberState::Waiting
        ) {
            return None;
        }
        member
            .agent_id
            .as_deref()
            .filter(|id| !id.trim().is_empty())
    }

    fn overview_members(&self) -> Vec<&FleetBoardMemberCursor> {
        let mut ordered = Vec::new();
        let mut seen = BTreeSet::new();
        if let Some(plan) = self.live_board.plan.as_ref() {
            for thread in &plan.threads {
                for task_name in &thread.tasks {
                    let key = normalize_member_key(task_name);
                    if let Some(member) = self.live_board.members.get(&key)
                        && seen.insert(key)
                    {
                        ordered.push(member);
                    }
                }
            }
        }
        for (key, member) in &self.live_board.members {
            if seen.insert(key.clone()) {
                ordered.push(member);
            }
        }
        ordered
    }

    fn filter_candidates(&self) -> Vec<String> {
        let mut set = BTreeSet::new();
        for post in &self.live_board.posts {
            let author = post.author.trim();
            if !author.is_empty() {
                set.insert(format!("@{author}"));
            }
            if let Some(channel) = post.channel.as_deref().filter(|c| !c.is_empty()) {
                set.insert(format!("#{channel}"));
            }
        }
        set.into_iter().collect()
    }

    fn cycle_board_filter(&mut self) {
        let candidates = self.filter_candidates();
        if candidates.is_empty() {
            self.board_filter = None;
            return;
        }
        self.board_filter = match self.board_filter.as_deref() {
            None => candidates.first().cloned(),
            Some(current) => candidates
                .iter()
                .position(|c| c == current)
                .and_then(|idx| candidates.get(idx + 1).cloned()),
        };
        self.board_scroll = None;
    }

    fn move_on_board(&mut self, delta: isize) {
        let max = self.board_max.get();
        let next = self
            .board_scroll
            .unwrap_or(max)
            .min(max)
            .saturating_add_signed(delta);
        self.board_scroll = (next < max).then_some(next);
    }

    fn filtered_posts(&self) -> Vec<&FleetBoardPost> {
        let Some(filter) = self.board_filter.as_deref() else {
            return self.live_board.posts.iter().collect();
        };
        if let Some(channel) = filter.strip_prefix('#') {
            self.live_board
                .posts
                .iter()
                .filter(|post| post.channel.as_deref() == Some(channel))
                .collect()
        } else if let Some(author) = filter.strip_prefix('@') {
            self.live_board
                .posts
                .iter()
                .filter(|post| {
                    post.author.eq_ignore_ascii_case(author)
                        || post.mentions.iter().any(|m| m.eq_ignore_ascii_case(author))
                })
                .collect()
        } else {
            self.live_board.posts.iter().collect()
        }
    }

    fn refresh(&mut self) {
        if self.pending.is_some() {
            return;
        }
        let workspace = self.workspace.clone();
        let locale = self.locale;
        let pinned = self.pinned.clone();
        let (send, receive) = oneshot::channel();
        tokio::spawn(async move {
            let result = codewhale_runtime::runtime_control::owner_work(move || {
                missions(&workspace, locale, pinned.as_deref())
            })
            .await;
            let _ = send.send(result);
        });
        self.pending = Some(receive);
    }

    fn focused(&self) -> Option<&crate::fleet_results::TaskRow> {
        self.missions.get(self.selected)?.tasks.get(self.task?)
    }

    fn open_session(&mut self) {
        if self.pending_board.is_some() || self.pending.is_some() {
            return;
        }
        let Some(task) = self.focused() else {
            return;
        };
        let Some(expected) = task.session.clone() else {
            return;
        };
        let task_id = task.id.clone();
        let mission = &self.missions[self.selected];
        let run_id = mission.id.clone();
        let locale = self.locale;
        let workspace = self.workspace.clone();
        let (send, receive) = oneshot::channel();
        tokio::spawn(async move {
            let result = crate::fleet_results::session_for_attempt(
                workspace, run_id, task_id, expected, locale,
            )
            .await;
            let _ = send.send(result.map(MissionResult::Session));
        });
        self.pending_board = Some((mission.name.clone(), receive));
    }

    fn open_result(&mut self, kind: FleetReviewKind) {
        if self.pending_board.is_some() || self.pending.is_some() {
            return;
        }
        let Some(mission) = self.missions.get(self.selected) else {
            return;
        };
        let workspace = self.workspace.clone();
        let locale = self.locale;
        let query = FleetReview {
            kind,
            run_id: Some(mission.id.clone()),
            task: self.focused().map(|task| task.id.clone()),
            details: kind == FleetReviewKind::Select,
        };
        let (send, receive) = oneshot::channel();
        tokio::spawn(async move {
            let _ = send.send(
                crate::fleet_results::review(workspace, query, locale)
                    .await
                    .map(MissionResult::Text),
            );
        });
        self.pending_board = Some((mission.name.clone(), receive));
    }

    fn open_board(&mut self) {
        if self.pending_board.is_none()
            && let Some(mission) = self.missions.get(self.selected)
        {
            self.history = Some(Box::new(history::History::open(
                &self.workspace,
                mission,
                self.locale,
            )));
        }
    }

    fn tab_titles(&self) -> Vec<(FleetBoardTab, String)> {
        vec![
            (FleetBoardTab::Overview, "1 Overview".to_string()),
            (
                FleetBoardTab::Board,
                if self.live_board.posts.is_empty() {
                    "2 Board".to_string()
                } else {
                    "2 Board ●".to_string()
                },
            ),
            (FleetBoardTab::Missions, "3 Missions".to_string()),
            (FleetBoardTab::Project, "4 Project".to_string()),
        ]
    }

    fn render_tab_bar(&self) -> Line<'static> {
        let tabs = self.tab_titles();
        let mut spans = Vec::new();
        for (idx, (tab, title)) in tabs.into_iter().enumerate() {
            if idx > 0 {
                spans.push(Span::styled("  ", Style::default().fg(palette::TEXT_MUTED)));
            }
            if tab == self.tab {
                spans.push(Span::styled(
                    format!("[{title}]"),
                    Style::default()
                        .fg(palette::WHALE_ACTION)
                        .add_modifier(Modifier::BOLD),
                ));
            } else {
                spans.push(Span::styled(
                    title,
                    Style::default().fg(palette::TEXT_MUTED),
                ));
            }
        }
        if let Some(filter) = self.board_filter.as_deref()
            && self.tab == FleetBoardTab::Board
        {
            spans.push(Span::styled(
                format!("   filter: {filter}"),
                Style::default().fg(palette::WHALE_ACTION),
            ));
        }
        Line::from(spans)
    }

    fn render_overview_lines(&self, height: usize) -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        if let Some(plan) = self.live_board.plan.as_ref() {
            if let Some(goal) = plan.goal.as_ref() {
                lines.push(Line::from(vec![
                    Span::styled(
                        label(&goal.title),
                        Style::default()
                            .fg(palette::TEXT_PRIMARY)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        if goal.line.is_empty() {
                            String::new()
                        } else {
                            format!(" — {}", label(&goal.line))
                        },
                        Style::default().fg(palette::TEXT_SECONDARY),
                    ),
                ]));
            } else if let Some(title) = plan.title.as_deref() {
                lines.push(Line::styled(
                    label(title),
                    Style::default()
                        .fg(palette::TEXT_PRIMARY)
                        .add_modifier(Modifier::BOLD),
                ));
            }
        } else if self.fleet_mode_active {
            lines.push(Line::styled(
                "Active Fleet session — waiting for mission plan or worker briefs.",
                Style::default().fg(palette::TEXT_SECONDARY),
            ));
        } else {
            lines.push(Line::styled(
                "No active Fleet session. Type /fleet <task> to start a coordinated Fleet run.",
                Style::default().fg(palette::TEXT_MUTED),
            ));
        }
        lines.push(Line::from(""));

        let members = self.overview_members();
        if members.is_empty() {
            lines.push(Line::styled(
                "No live Fleet members yet.",
                Style::default().fg(palette::TEXT_MUTED),
            ));
            lines.truncate(height);
            return lines;
        }

        let mut shown = BTreeSet::new();
        let mut row_index = 0usize;
        let mut selected_line = 0usize;
        let mut push_member = |lines: &mut Vec<Line<'static>>, member| {
            let selected = row_index == self.overview_selected;
            if selected {
                selected_line = lines.len();
            }
            lines.push(self.render_member_line(member, selected));
            row_index += 1;
        };
        if let Some(plan) = self.live_board.plan.as_ref() {
            for thread in &plan.threads {
                let mut thread_members = Vec::new();
                for task_name in &thread.tasks {
                    let key = normalize_member_key(task_name);
                    if let Some(member) = self.live_board.members.get(&key)
                        && shown.insert(key)
                    {
                        thread_members.push(member);
                    }
                }
                if thread_members.is_empty() {
                    continue;
                }
                let heading = if thread.goal.is_empty() {
                    format!("▸ {}", label(&thread.title))
                } else {
                    format!("▸ {} — {}", label(&thread.title), label(&thread.goal))
                };
                lines.push(Line::styled(
                    heading,
                    Style::default()
                        .fg(palette::TEXT_SECONDARY)
                        .add_modifier(Modifier::BOLD),
                ));
                for member in thread_members {
                    push_member(&mut lines, member);
                }
            }
        }

        let unassigned: Vec<&FleetBoardMemberCursor> = self
            .live_board
            .members
            .iter()
            .filter(|(key, _)| !shown.contains(*key))
            .map(|(_, member)| member)
            .collect();
        if !unassigned.is_empty() {
            if !shown.is_empty() {
                lines.push(Line::styled(
                    "▸ Members",
                    Style::default()
                        .fg(palette::TEXT_SECONDARY)
                        .add_modifier(Modifier::BOLD),
                ));
            }
            for member in unassigned {
                push_member(&mut lines, member);
            }
        }
        let offset = (selected_line + 1).saturating_sub(height);
        lines.into_iter().skip(offset).take(height).collect()
    }

    fn render_member_line(&self, member: &FleetBoardMemberCursor, selected: bool) -> Line<'static> {
        let (badge, badge_color) = member_state_badge(member, self.locale);
        let mark = if selected { "› " } else { "  " };
        let task_desc = self
            .live_board
            .plan
            .as_ref()
            .and_then(|plan| {
                plan.tasks
                    .iter()
                    .find(|(k, _)| normalize_member_key(k) == normalize_member_key(&member.name))
                    .map(|(_, v)| label(v))
            })
            .unwrap_or_default();
        let mut meta = Vec::new();
        if !member.model.is_empty() {
            meta.push(label(&member.model));
        }
        if !member.workspace.is_empty() {
            meta.push(label(&member.workspace));
        }
        if member.last_read_seq > 0 {
            meta.push(format!("read #{}", member.last_read_seq));
        }
        let mut spans = vec![
            Span::styled(
                mark.to_string(),
                Style::default().fg(if selected {
                    palette::WHALE_ACTION
                } else {
                    palette::TEXT_MUTED
                }),
            ),
            Span::styled(badge, Style::default().fg(badge_color)),
            Span::raw(" "),
            Span::styled(
                format!("@{}", label(&member.name)),
                Style::default()
                    .fg(palette::TEXT_PRIMARY)
                    .add_modifier(if selected {
                        Modifier::BOLD
                    } else {
                        Modifier::empty()
                    }),
            ),
        ];
        if !task_desc.is_empty() {
            spans.push(Span::styled(
                format!(" · {task_desc}"),
                Style::default().fg(palette::TEXT_SECONDARY),
            ));
        }
        if !meta.is_empty() {
            spans.push(Span::styled(
                format!("  [{}]", meta.join(" · ")),
                Style::default().fg(palette::TEXT_MUTED),
            ));
        }
        Line::from(spans)
    }

    fn render_board_blocks(&self) -> Vec<(u64, Vec<Line<'static>>)> {
        let posts = self.filtered_posts();
        let mut blocks = Vec::new();
        for post in posts {
            let kind_color = match post.kind {
                FleetBoardPostKind::Brief => palette::WHALE_ACTION,
                FleetBoardPostKind::Plan => palette::WHALE_ACTION,
                FleetBoardPostKind::Stall => palette::STATUS_WARNING,
                FleetBoardPostKind::System => palette::TEXT_MUTED,
                FleetBoardPostKind::Message => palette::TEXT_PRIMARY,
            };
            let mut header = vec![
                Span::styled(
                    format!("#{} ", post.seq),
                    Style::default()
                        .fg(palette::TEXT_MUTED)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("@{}", label(&post.author)),
                    Style::default().fg(kind_color).add_modifier(Modifier::BOLD),
                ),
            ];
            if !post.mentions.is_empty() {
                let targets = post
                    .mentions
                    .iter()
                    .map(|m| format!("@{m}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                header.push(Span::styled(
                    format!(" → {targets}"),
                    Style::default().fg(palette::TEXT_SECONDARY),
                ));
            }
            if let Some(channel) = post.channel.as_deref() {
                header.push(Span::styled(
                    format!(" #{channel}"),
                    Style::default().fg(palette::WHALE_ACTION),
                ));
            }
            let mut block = vec![Line::from(header)];
            for body_line in post.body.lines() {
                block.push(Line::styled(
                    format!("  {}", board_text(body_line)),
                    Style::default().fg(palette::TEXT_PRIMARY),
                ));
            }
            block.push(Line::from(""));
            blocks.push((post.seq, block));
        }
        blocks
    }

    fn render_board_lines(&self) -> Vec<Line<'static>> {
        let blocks = self.render_board_blocks();
        if blocks.is_empty() {
            return vec![Line::styled(
                if self.board_filter.is_some() {
                    "No board messages match this filter. Press f to cycle filters."
                } else {
                    "No messages on the live Fleet board yet."
                },
                Style::default().fg(palette::TEXT_MUTED),
            )];
        }
        blocks.into_iter().flat_map(|(_, lines)| lines).collect()
    }
}

impl ModalView for FleetMissionsView {
    fn kind(&self) -> ModalKind {
        ModalKind::FleetMissions
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn input_context_id(&self) -> usize {
        usize::from(self.history.is_some())
    }

    fn set_locale(&mut self, locale: Locale) {
        if self.locale != locale {
            self.locale = locale;
            if let Some(history) = &mut self.history {
                history.set_locale(locale);
            }
            self.pending = None;
            self.refresh();
        }
    }

    fn handle_key(&mut self, key: KeyEvent) -> ViewAction {
        if key.kind == KeyEventKind::Release
            || (key.kind == KeyEventKind::Repeat
                && matches!(key.code, KeyCode::Char('c') | KeyCode::Enter))
        {
            return ViewAction::None;
        }
        if let Some(history) = &mut self.history {
            return match history.handle_key(key) {
                ViewAction::Close => {
                    self.history = None;
                    ViewAction::Redraw
                }
                action => action,
            };
        }
        if self.tab == FleetBoardTab::Project
            && let Some(action) = self.project.handle(key, &self.workspace)
        {
            return action;
        }
        if let Some(agent_id) = self.armed_stop.take() {
            if key.code == KeyCode::Esc {
                return ViewAction::Redraw;
            }
            if key.modifiers.is_empty()
                && matches!(key.code, KeyCode::Char('c') | KeyCode::Enter)
                && self.stop_target() == Some(agent_id.as_str())
            {
                return ViewAction::Emit(ViewEvent::SidebarAgentCancel { agent_id });
            }
        }
        match key.code {
            KeyCode::Esc if self.tab == FleetBoardTab::Missions && self.task.take().is_some() => {
                return ViewAction::Redraw;
            }
            KeyCode::Esc => return ViewAction::Close,
            KeyCode::Tab | KeyCode::Right => {
                self.change_tab(self.tab.next());
                return ViewAction::Redraw;
            }
            KeyCode::BackTab | KeyCode::Left => {
                self.change_tab(self.tab.prev());
                return ViewAction::Redraw;
            }
            KeyCode::Char('1') => {
                self.change_tab(FleetBoardTab::Overview);
                return ViewAction::Redraw;
            }
            KeyCode::Char('2') => {
                self.change_tab(FleetBoardTab::Board);
                return ViewAction::Redraw;
            }
            KeyCode::Char('4') => {
                self.change_tab(FleetBoardTab::Project);
                return ViewAction::Redraw;
            }
            KeyCode::Char('3') => {
                self.change_tab(FleetBoardTab::Missions);
                return ViewAction::Redraw;
            }
            _ => {}
        }

        match self.tab {
            FleetBoardTab::Overview => {
                let count = self.overview_members().len();
                if let Some(motion) = codewhale_tui_kit::list_nav::motion(&key)
                    && let Some(row) =
                        codewhale_tui_kit::list_nav::apply(self.overview_selected, count, 8, motion)
                {
                    self.overview_selected = row;
                    return ViewAction::Redraw;
                }
                match key.code {
                    KeyCode::Enter => {
                        let agent_id = self
                            .overview_members()
                            .get(self.overview_selected)
                            .and_then(|m| m.agent_id.clone());
                        agent_id.map_or(ViewAction::None, |agent_id| {
                            ViewAction::Emit(ViewEvent::OpenAgentTranscript { agent_id })
                        })
                    }
                    KeyCode::Char('c') if key.modifiers.is_empty() => {
                        self.armed_stop = self.stop_target().map(str::to_owned);
                        ViewAction::Redraw
                    }
                    _ => ViewAction::None,
                }
            }
            FleetBoardTab::Project => ViewAction::None,
            FleetBoardTab::Board => match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    self.move_on_board(-1);
                    ViewAction::Redraw
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    self.move_on_board(1);
                    ViewAction::Redraw
                }
                KeyCode::PageUp => {
                    self.move_on_board(-8);
                    ViewAction::Redraw
                }
                KeyCode::PageDown => {
                    self.move_on_board(8);
                    ViewAction::Redraw
                }
                KeyCode::Home | KeyCode::Char('g') => {
                    self.board_scroll = Some(0);
                    ViewAction::Redraw
                }
                KeyCode::End | KeyCode::Char('G') => {
                    self.board_scroll = None;
                    ViewAction::Redraw
                }
                KeyCode::Char('f') => {
                    self.cycle_board_filter();
                    ViewAction::Redraw
                }
                _ => ViewAction::None,
            },
            FleetBoardTab::Missions => {
                if let Some(motion) = codewhale_tui_kit::list_nav::motion(&key) {
                    if let (Some(task), Some(mission)) =
                        (self.task, self.missions.get(self.selected))
                    {
                        if let Some(row) =
                            codewhale_tui_kit::list_nav::apply(task, mission.tasks.len(), 8, motion)
                        {
                            self.task = Some(row);
                            return ViewAction::Redraw;
                        }
                    } else if let Some(row) = codewhale_tui_kit::list_nav::apply(
                        self.selected,
                        self.missions.len(),
                        8,
                        motion,
                    ) {
                        self.selected = row;
                        return ViewAction::Redraw;
                    }
                }
                match key.code {
                    KeyCode::Char('t') if key.modifiers.is_empty() => {
                        self.task = if self.task.is_none()
                            && self
                                .missions
                                .get(self.selected)
                                .is_some_and(|m| !m.tasks.is_empty())
                        {
                            Some(0)
                        } else {
                            None
                        };
                        ViewAction::Redraw
                    }
                    KeyCode::Char('s') if key.modifiers.is_empty() => {
                        self.open_session();
                        ViewAction::Redraw
                    }
                    KeyCode::Char('r') => {
                        self.refresh();
                        ViewAction::Redraw
                    }
                    KeyCode::Char('b') => {
                        self.open_board();
                        ViewAction::Redraw
                    }
                    KeyCode::Enter | KeyCode::Char('d' | 'v') if key.modifiers.is_empty() => {
                        let kind = match key.code {
                            KeyCode::Char('d') => FleetReviewKind::Changes,
                            KeyCode::Char('v') => FleetReviewKind::Checks,
                            _ => FleetReviewKind::Select,
                        };
                        self.open_result(kind);
                        ViewAction::Redraw
                    }
                    _ => ViewAction::None,
                }
            }
        }
    }

    fn handle_paste(&mut self, text: &str) -> bool {
        self.history
            .as_mut()
            .is_some_and(|history| history.pager.handle_paste(text))
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) -> ViewAction {
        if let Some(history) = &mut self.history {
            return history.pager.handle_mouse(mouse);
        }
        let position = ratatui::layout::Position::new(mouse.column, mouse.row);
        if mouse.kind == MouseEventKind::Down(MouseButton::Left)
            && let Some(tab) = self
                .tab_hitboxes
                .borrow()
                .iter()
                .find_map(|(rect, tab)| rect.contains(position).then_some(*tab))
        {
            if tab != self.tab {
                self.change_tab(tab);
                return ViewAction::Redraw;
            }
            return ViewAction::None;
        }
        match self.tab {
            FleetBoardTab::Board => match mouse.kind {
                MouseEventKind::Down(MouseButton::Left) => {
                    let seq = self
                        .board_post_hitboxes
                        .borrow()
                        .iter()
                        .find_map(|(rect, seq)| rect.contains(position).then_some(*seq));
                    let Some(post) = seq
                        .and_then(|seq| self.live_board.posts.iter().find(|post| post.seq == seq))
                    else {
                        return ViewAction::None;
                    };
                    let content = post
                        .body
                        .lines()
                        .map(board_text)
                        .collect::<Vec<_>>()
                        .join("\n");
                    ViewAction::Emit(ViewEvent::OpenTextPager {
                        title: format!("Board post #{} @{}", post.seq, label(&post.author)),
                        content,
                    })
                }
                MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                    self.move_on_board(if mouse.kind == MouseEventKind::ScrollUp {
                        -1
                    } else {
                        1
                    });
                    ViewAction::Redraw
                }
                _ => ViewAction::None,
            },
            FleetBoardTab::Project => match mouse.kind {
                MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                    let delta = if mouse.kind == MouseEventKind::ScrollUp {
                        -1
                    } else {
                        1
                    };
                    if self.project.move_selection(delta) {
                        ViewAction::Redraw
                    } else {
                        ViewAction::None
                    }
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    let Some((body_y, height)) = self.project_body.get() else {
                        return ViewAction::None;
                    };
                    if mouse.row < body_y {
                        return ViewAction::None;
                    }
                    let row = usize::from(mouse.row - body_y);
                    if self.project.select_row(row, height) {
                        ViewAction::Redraw
                    } else {
                        ViewAction::None
                    }
                }
                _ => ViewAction::None,
            },
            FleetBoardTab::Overview => match mouse.kind {
                MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                    let code = if mouse.kind == MouseEventKind::ScrollUp {
                        KeyCode::Up
                    } else {
                        KeyCode::Down
                    };
                    self.handle_key(KeyEvent::new(code, mouse.modifiers))
                }
                _ => ViewAction::None,
            },
            FleetBoardTab::Missions => {
                if self.pending_board.is_some() {
                    return ViewAction::None;
                }
                match mouse.kind {
                    MouseEventKind::Down(MouseButton::Left) => {
                        let row = self
                            .hitboxes
                            .borrow()
                            .iter()
                            .find_map(|(rect, row)| rect.contains(position).then_some(*row));
                        match row {
                            Some(MissionRow::Mission(idx)) if idx < self.missions.len() => {
                                self.selected = idx;
                                self.task = None;
                            }
                            Some(MissionRow::Task(idx))
                                if self
                                    .missions
                                    .get(self.selected)
                                    .is_some_and(|mission| idx < mission.tasks.len()) =>
                            {
                                self.task = Some(idx);
                            }
                            _ => return ViewAction::None,
                        }
                        ViewAction::Redraw
                    }
                    MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                        let code = if mouse.kind == MouseEventKind::ScrollUp {
                            KeyCode::Up
                        } else {
                            KeyCode::Down
                        };
                        self.handle_key(KeyEvent::new(code, mouse.modifiers))
                    }
                    _ => ViewAction::None,
                }
            }
        }
    }

    fn tick(&mut self) -> ViewAction {
        if let Some(history) = &mut self.history {
            return history.tick();
        }
        if self.project.poll() {
            return ViewAction::Redraw;
        }
        if let Some((title, pending)) = self.pending_board.as_mut() {
            let result = match pending.try_recv() {
                Ok(result) => result,
                Err(oneshot::error::TryRecvError::Empty) => return ViewAction::None,
                Err(error) => Err(error.into()),
            };
            let title = title.clone();
            self.pending_board = None;
            return ViewAction::Emit(match result {
                Ok(MissionResult::Session(id)) => ViewEvent::ExecutePanelCommand {
                    command: format!("/sessions open {id}"),
                    pager_title: None,
                },
                Ok(MissionResult::Text(content)) => ViewEvent::OpenTextPager { title, content },
                Err(error) => ViewEvent::OpenTextPager {
                    title,
                    content: label(&error.to_string()),
                },
            });
        }
        let Some(pending) = self.pending.as_mut() else {
            if let Some((next, until)) = self.polling {
                if Instant::now() >= until {
                    self.polling = None;
                    return ViewAction::Redraw;
                }
                if Instant::now() >= next {
                    self.refresh();
                }
            }
            return ViewAction::None;
        };
        let result = match pending.try_recv() {
            Ok(result) => result,
            Err(oneshot::error::TryRecvError::Empty) => return ViewAction::None,
            Err(error) => Err(error.into()),
        };
        self.pending = None;
        self.hitboxes.borrow_mut().clear();
        match result {
            Ok(rows) => {
                let previous = self.missions.get(self.selected);
                self.task = previous.and_then(|run| {
                    let task = run.tasks.get(self.task?)?;
                    rows.iter()
                        .find(|r| r.id == run.id)?
                        .tasks
                        .iter()
                        .position(|row| row.id == task.id)
                });
                self.selected = previous
                    .and_then(|run| rows.iter().position(|row| row.id == run.id))
                    .unwrap_or(0);
                self.polling = self.polling.and_then(|(_, until)| {
                    rows.first()
                        .filter(|r| {
                            matches!(
                                r.status,
                                FleetRunStatus::Pending
                                    | FleetRunStatus::Queued
                                    | FleetRunStatus::Running
                            )
                        })
                        .map(|_| (Instant::now() + Duration::from_secs(2), until))
                });
                self.missions = rows;
                self.error = None;
            }
            Err(error) => {
                self.polling = None;
                self.task = None;
                self.missions.clear();
                self.selected = 0;
                self.error = Some(label(&error.to_string()));
            }
        }
        ViewAction::Redraw
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        self.hitboxes.borrow_mut().clear();
        self.tab_hitboxes.borrow_mut().clear();
        self.board_post_hitboxes.borrow_mut().clear();
        self.project_body.set(None);
        if let Some(history) = &self.history {
            return history.pager.render(area, buf);
        }
        let popup = centered_modal_area(area, 98, 26, 44, 11);
        let (inner, _) = render_rounded_modal(
            area,
            popup,
            buf,
            SurfaceFrame::new(if self.polling.is_some() {
                "/fleet watch"
            } else {
                "Fleet Board"
            }),
        );
        let confirm_stop = [ActionHint::new(
            "c/Enter",
            tr(self.locale, MessageId::WorkSurfaceStopConfirmHint),
        )];
        let mut hints_overview = vec![ActionHint::new(
            "Tab/1-4",
            tr(self.locale, MessageId::PickerActionSwitch),
        )];
        if !self.overview_members().is_empty() {
            hints_overview.push(ActionHint::new(
                "↑/↓",
                tr(self.locale, MessageId::PickerActionMove),
            ));
            hints_overview.push(ActionHint::new("Enter", "Peek"));
        }
        if self.stop_target().is_some() {
            hints_overview.push(ActionHint::new(
                "c",
                tr(self.locale, MessageId::SidebarStopControl),
            ));
        }
        hints_overview.push(ActionHint::new(
            "Esc",
            tr(self.locale, MessageId::SessionsActionClose),
        ));
        let hints_board = [
            ActionHint::new("Tab/1-4", "Switch tab"),
            ActionHint::new("↑/↓", "Scroll"),
            ActionHint::new("f", "Filter"),
            ActionHint::new("End", "Latest"),
            ActionHint::new("4", "Pin to project"),
            ActionHint::new("Esc", tr(self.locale, MessageId::SessionsActionClose)),
        ];
        let mut hints_missions = vec![ActionHint::new(
            "Tab/1-4",
            tr(self.locale, MessageId::PickerActionSwitch),
        )];
        if self.missions.len() > 1 || self.task.is_some() {
            hints_missions.push(ActionHint::new(
                "↑/↓",
                tr(self.locale, MessageId::PickerActionMove),
            ));
        }
        if let Some(mission) = self.missions.get(self.selected) {
            if self.focused().is_some_and(|task| task.session.is_some()) {
                hints_missions.push(ActionHint::new(
                    "s",
                    tr(self.locale, MessageId::CtxInspSession),
                ));
            }
            if !mission.tasks.is_empty() && self.task.is_none() {
                hints_missions.push(ActionHint::new(
                    "t",
                    tr(self.locale, MessageId::ConfigChoiceRailTasks),
                ));
            }
            hints_missions.extend([
                ActionHint::new("Enter", tr(self.locale, MessageId::CtxInspActionSelect)),
                ActionHint::new("d", tr(self.locale, MessageId::FleetResultChanges)),
                ActionHint::new("v", tr(self.locale, MessageId::FleetResultChecks)),
                ActionHint::new("b", "Board"),
            ]);
        }
        hints_missions.extend([
            ActionHint::new("r", tr(self.locale, MessageId::SubagentsActionRefresh)),
            ActionHint::new(
                "Esc",
                tr(
                    self.locale,
                    if self.task.is_some() {
                        MessageId::SetupActionBack
                    } else {
                        MessageId::SessionsActionClose
                    },
                ),
            ),
        ]);
        let project_hints = self.project.hints();
        let hints: &[ActionHint] = match self.tab {
            FleetBoardTab::Project => &project_hints,
            FleetBoardTab::Overview if self.armed_stop.is_some() => &confirm_stop,
            FleetBoardTab::Overview => &hints_overview,
            FleetBoardTab::Board => &hints_board,
            FleetBoardTab::Missions => &hints_missions,
        };
        let content = render_modal_footer(inner, buf, hints);
        if content.height == 0 {
            return;
        }
        let tab_area = Rect {
            x: content.x,
            y: content.y,
            width: content.width,
            height: 1,
        };
        {
            let mut x = tab_area.x;
            let mut hitboxes = self.tab_hitboxes.borrow_mut();
            for (idx, (tab, title)) in self.tab_titles().into_iter().enumerate() {
                if idx > 0 {
                    x = x.saturating_add(2);
                }
                let width = u16::try_from(title.chars().count()).unwrap_or(u16::MAX)
                    + if tab == self.tab { 2 } else { 0 };
                hitboxes.push((
                    Rect {
                        x,
                        y: tab_area.y,
                        width,
                        height: 1,
                    },
                    tab,
                ));
                x = x.saturating_add(width);
            }
        }
        Paragraph::new(vec![self.render_tab_bar()]).render(tab_area, buf);

        if content.height <= 2 {
            return;
        }
        let body_area = Rect {
            x: content.x,
            y: content.y.saturating_add(2),
            width: content.width,
            height: content.height.saturating_sub(2),
        };

        let lines: Vec<Line<'_>> = match self.tab {
            FleetBoardTab::Overview => self.render_overview_lines(body_area.height.into()),
            FleetBoardTab::Board => {
                let blocks = self.render_board_blocks();
                let mut lines = Vec::new();
                for (_, block) in &blocks {
                    lines.extend(block.iter().cloned());
                }
                let board = Paragraph::new(lines).wrap(Wrap { trim: false });
                let width = body_area.width.max(1);
                let max_scroll = board
                    .line_count(width)
                    .saturating_sub(usize::from(body_area.height));
                self.board_max.set(max_scroll);
                let offset = self.board_scroll.unwrap_or(max_scroll).min(max_scroll);
                // Record each post's wrapped screen rect so a click opens the
                // post it landed on.
                let body_height = usize::from(body_area.height);
                let mut cursor = 0usize;
                let mut hitboxes = self.board_post_hitboxes.borrow_mut();
                for (seq, block) in &blocks {
                    let height = Paragraph::new(block.clone())
                        .wrap(Wrap { trim: false })
                        .line_count(width)
                        .max(1);
                    let start = cursor;
                    let end = cursor.saturating_add(height);
                    cursor = end;
                    let visible_start = start.max(offset);
                    let visible_end = end.min(offset.saturating_add(body_height));
                    if visible_start < visible_end {
                        hitboxes.push((
                            Rect {
                                x: body_area.x,
                                y: body_area.y.saturating_add(
                                    u16::try_from(visible_start - offset).unwrap_or(u16::MAX),
                                ),
                                width: body_area.width,
                                height: u16::try_from(visible_end - visible_start)
                                    .unwrap_or(u16::MAX),
                            },
                            *seq,
                        ));
                    }
                }
                board
                    .scroll((u16::try_from(offset).unwrap_or(u16::MAX), 0))
                    .render(body_area, buf);
                return;
            }
            FleetBoardTab::Project => {
                self.project_body
                    .set(Some((body_area.y, usize::from(body_area.height))));
                Paragraph::new(self.project.lines(body_area.height.into())).render(body_area, buf);
                return;
            }
            FleetBoardTab::Missions => {
                if let Some(error) = self.error.as_deref() {
                    vec![Line::from(error)]
                } else if self.pending_board.is_some() {
                    vec![Line::from("Loading board…")]
                } else if self.missions.is_empty() {
                    vec![Line::from(if self.pending.is_some() {
                        "Loading missions…"
                    } else {
                        "No durable missions in this workspace. Run /fleet <task> for a live session or `codewhale fleet run <task-file>` for a durable run."
                    })]
                } else {
                    let mission = &self.missions[self.selected];
                    let visible = usize::from(body_area.height).saturating_sub(4).clamp(1, 3);
                    let offset = self
                        .selected
                        .saturating_sub(visible / 2)
                        .min(self.missions.len().saturating_sub(visible));
                    let mut area = body_area;
                    for (index, row) in self.missions.iter().enumerate().skip(offset).take(visible)
                    {
                        let (mark, color) = if index == self.selected {
                            ("›", palette::WHALE_ACTION)
                        } else {
                            (" ", palette::TEXT_MUTED)
                        };
                        let rect = Rect { height: 1, ..area };
                        let line = Line::styled(
                            format!(
                                "{mark} {} · {}",
                                row.name,
                                crate::fleet_results::run_label(self.locale, &row.status)
                            ),
                            Style::default().fg(color),
                        );
                        Paragraph::new(line).render(rect, buf);
                        self.hitboxes
                            .borrow_mut()
                            .push((rect, MissionRow::Mission(index)));
                        area.y += 1;
                        area.height = area.height.saturating_sub(1);
                    }
                    if area.height == 0 {
                        return;
                    }
                    let total = Line::styled(
                        mission.summary.as_str(),
                        Style::default().add_modifier(Modifier::BOLD),
                    );
                    Paragraph::new(total).render(Rect { height: 1, ..area }, buf);
                    area.y += 1;
                    area.height -= 1;
                    let mut offset = self.task.unwrap_or(0);
                    let mut available = usize::from(area.height) / 2;
                    while offset > 0 {
                        let cost = Paragraph::new(mission.tasks[offset - 1].text.as_str())
                            .wrap(Wrap { trim: false })
                            .line_count(area.width.max(1))
                            .max(1);
                        if cost > available {
                            break;
                        }
                        available -= cost;
                        offset -= 1;
                    }
                    let mut cursor = area;
                    for (index, row) in mission.tasks.iter().enumerate().skip(offset) {
                        if cursor.height == 0 {
                            break;
                        }
                        let focused = self.task == Some(index);
                        let line = if focused {
                            Line::styled(
                                format!("› {}", row.text),
                                Style::default().fg(palette::WHALE_ACTION),
                            )
                        } else {
                            Line::from(row.text.as_str())
                        };
                        let paragraph = Paragraph::new(line).wrap(Wrap { trim: false });
                        let height = u16::try_from(paragraph.line_count(cursor.width.max(1)))
                            .unwrap_or(u16::MAX)
                            .max(1)
                            .min(cursor.height);
                        let rect = Rect { height, ..cursor };
                        paragraph.render(rect, buf);
                        self.hitboxes
                            .borrow_mut()
                            .push((rect, MissionRow::Task(index)));
                        cursor.y += height;
                        cursor.height -= height;
                    }
                    return;
                }
            }
        };
        let paragraph = Paragraph::new(lines);
        if self.tab == FleetBoardTab::Overview {
            paragraph.render(body_area, buf);
        } else {
            paragraph.wrap(Wrap { trim: false }).render(body_area, buf);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_engine::tools::subagent::{FleetPlan, FleetPlanGoal, FleetPlanThread};
    use crossterm::event::KeyModifiers;

    #[tokio::test]
    async fn mission_outputs_follow_the_current_lease_and_keep_the_retry_session() {
        use codewhale_engine::fleet::ledger::FleetTaskLedgerStatus;
        use codewhale_protocol::fleet::{FleetReceipt, FleetRun};
        use serde_json::json;

        let dir = tempfile::tempdir().unwrap();
        let ledger = FleetLedger::open(dir.path()).unwrap();
        let at = "2026-12-01T12:00:00Z";
        let run: FleetRun = serde_json::from_value(json!({
            "id":"r","name":"Sample","status":"running","created_at":at,
            "task_specs":[{"id":"t","name":"Layout","instructions":"Check layout"}]
        }))
        .unwrap();
        ledger.create_run(&run).unwrap();
        ledger
            .enqueue(
                serde_json::from_value(json!({
                    "run_id":"r","task_id":"t","priority":0,"enqueued_at":at
                }))
                .unwrap(),
            )
            .unwrap();
        let row = || {
            missions(dir.path(), Locale::En, None)
                .unwrap()
                .remove(0)
                .tasks
                .remove(0)
        };
        let session = |n| {
            crate::fleet_results::session_for_attempt(
                dir.path().to_owned(),
                "r".into(),
                "t".into(),
                (n, format!("session-{n}")),
                Locale::En,
            )
        };
        for attempt in 1..=2 {
            ledger.lease_task(&run.id, "t", "w", at, None).unwrap();
            assert_eq!(row().text, format!("Layout · Running · Attempt {attempt}"));
            assert_eq!(row().session, None);
            assert!(session(1).await.is_err());
            ledger
                .mark_task_terminal_status(
                    &run.id,
                    "t",
                    Some("w"),
                    at,
                    FleetTaskLedgerStatus::Completed,
                )
                .unwrap();
            assert_eq!(
                row().text,
                format!("Layout · Finished · Unchecked · Attempt {attempt}")
            );
            let receipt: FleetReceipt = serde_json::from_value(json!({
                "run_id":"r","task_id":"t","worker_id":"w","attempt":attempt,
                "completed_at":at,"result":"pass","saved_session_id":format!("session-{attempt}"),
                "artifacts":[{"kind":"report","path":"private/preview.png"}]
            }))
            .unwrap();
            ledger.record_receipt(receipt).unwrap();
            let current = row();
            assert_eq!(current.text.contains("preview.png"), attempt == 1);
            assert!(!current.text.contains("private"));
            assert!(current.text.contains("Finished · Passed"));
            assert!(!current.text.contains("session-"));
            assert_eq!(
                session(attempt).await.unwrap(),
                format!("session-{attempt}")
            );
            assert_eq!(
                current.session,
                Some((attempt, format!("session-{attempt}")))
            );
            if attempt == 2 {
                assert!(session(1).await.is_err());
            }
        }
    }

    #[test]
    fn a_mission_read_does_not_create_a_ledger() {
        let workspace = tempfile::tempdir().unwrap();
        assert!(
            missions(workspace.path(), Locale::En, None)
                .unwrap()
                .is_empty()
        );
        assert!(!workspace.path().join(".codewhale").exists());
    }

    #[tokio::test]
    async fn fleet_task_focus_tracks_pointer_keyboard_and_wrapped_rows() {
        let workspace = tempfile::tempdir().unwrap();
        let mut view = FleetMissionsView::new(
            workspace.path().to_owned(),
            Locale::En,
            LiveFleetBoardState::default(),
            false,
        );
        view.pending = None;
        view.missions = vec![Mission {
            id: "fleet-1234abcd".into(),
            name: "Settings".into(),
            status: FleetRunStatus::Completed,
            summary: "2/2 Finished".into(),
            tasks: (0..9)
                .map(|n| crate::fleet_results::TaskRow {
                    id: n.to_string(),
                    text: format!(
                        "Task {n} · Finished · Unchecked · settings/component-{n}.rs · Attempt 2"
                    ),
                    session: None,
                })
                .collect(),
        }];
        let area = Rect::new(0, 0, 90, 24);
        let mut buf = Buffer::empty(area);
        view.render(area, &mut buf);
        let second = view
            .hitboxes
            .borrow()
            .iter()
            .find_map(|(rect, row)| matches!(row, MissionRow::Task(1)).then_some(*rect))
            .unwrap();
        view.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: second.x,
            row: second.y,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(view.focused().unwrap().id, "1");
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        view.handle_key(key(KeyCode::End));
        assert_eq!(view.focused().unwrap().id, "8");
        let small = Rect::new(0, 0, 52, 16);
        view.render(small, &mut Buffer::empty(small));
        assert!(
            view.hitboxes
                .borrow()
                .iter()
                .any(|(_, row)| matches!(row, MissionRow::Task(8)))
        );
        assert!(matches!(
            view.handle_key(key(KeyCode::Esc)),
            ViewAction::Redraw
        ));
        assert!(view.focused().is_none());
        view.handle_key(key(KeyCode::Char('t')));
        assert_eq!(view.focused().unwrap().id, "0");
        view.handle_key(key(KeyCode::Char('s')));
        assert!(view.pending_board.is_none());
    }

    #[tokio::test]
    async fn fleet_tabs_posts_and_wheel_respond_to_mouse_on_every_tab() {
        let workspace = tempfile::tempdir().unwrap();
        let mut board = LiveFleetBoardState::default();
        for seq in 1..=6u64 {
            board.apply_post(FleetBoardPost {
                seq,
                author: "worker".into(),
                mentions: vec![],
                channel: None,
                body: format!("post {seq} line one\nline two\nline three\nline four"),
                kind: FleetBoardPostKind::Message,
                created_at_ms: seq,
            });
        }
        let mut view = FleetMissionsView::new(workspace.path().to_owned(), Locale::En, board, true);
        view.pending = None;
        let area = Rect::new(0, 0, 100, 24);
        let mut buf = Buffer::empty(area);
        view.render(area, &mut buf);
        let tab_rect = |view: &FleetMissionsView, wanted: FleetBoardTab| {
            view.tab_hitboxes
                .borrow()
                .iter()
                .find_map(|(rect, tab)| (*tab == wanted).then_some(*rect))
                .unwrap_or_else(|| panic!("missing hitbox for {wanted:?}"))
        };
        let click = |rect: Rect| MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: rect.x + 1,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        };

        let board_tab = tab_rect(&view, FleetBoardTab::Board);
        assert!(matches!(
            view.handle_mouse(click(board_tab)),
            ViewAction::Redraw
        ));
        assert_eq!(view.tab, FleetBoardTab::Board);
        view.render(area, &mut buf);
        let (post_rect, seq) = view
            .board_post_hitboxes
            .borrow()
            .first()
            .copied()
            .expect("visible board post hitbox");
        let action = view.handle_mouse(click(Rect {
            x: post_rect.x + 1,
            y: post_rect.y,
            ..post_rect
        }));
        let ViewAction::Emit(ViewEvent::OpenTextPager { title, content }) = action else {
            panic!("clicking a board post must open it, got {action:?}");
        };
        assert!(title.contains(&format!("#{seq}")), "{title}");
        assert!(
            content.contains(&format!("post {seq} line one")),
            "{content}"
        );
        assert!(!content.contains('\u{1b}'), "{content}");

        // Wheel scrolls the Board instead of being dropped.
        let wheel = MouseEvent {
            kind: MouseEventKind::ScrollUp,
            column: post_rect.x + 1,
            row: post_rect.y,
            modifiers: KeyModifiers::NONE,
        };
        assert!(matches!(view.handle_mouse(wheel), ViewAction::Redraw));
        assert!(
            view.board_scroll.is_some(),
            "wheel moved the board viewport"
        );

        let project_tab = tab_rect(&view, FleetBoardTab::Project);
        assert!(matches!(
            view.handle_mouse(click(project_tab)),
            ViewAction::Redraw
        ));
        assert_eq!(view.tab, FleetBoardTab::Project);
        view.render(area, &mut buf);
        // The project body records its origin for entry clicks; wheel moves a
        // selection once entries exist.
        let body = view.project_body.get().expect("project body origin");
        assert!(body.1 > 0);
    }

    #[tokio::test]
    async fn fleet_stop_requires_fresh_confirmation_for_the_same_live_agent() {
        let workspace = tempfile::tempdir().unwrap();
        let mut board = LiveFleetBoardState::default();
        for name in ["a", "b"] {
            board.apply_member(FleetBoardMemberCursor {
                name: name.to_string(),
                agent_id: Some(name.to_string()),
                role: "explore".to_string(),
                model: "step-5".to_string(),
                workspace: "shared".to_string(),
                state: FleetBoardMemberState::Working,
                parked_on: None,
                last_read_seq: 0,
                last_post_seq: 0,
                updated_at_ms: 1,
            });
        }
        let mut view = FleetMissionsView::new(
            workspace.path().to_path_buf(),
            Locale::En,
            board.clone(),
            true,
        );
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        let stop = key(KeyCode::Char('c'));
        assert!(matches!(view.handle_key(stop), ViewAction::Redraw));
        let area = Rect::new(0, 0, 100, 28);
        let mut buf = Buffer::empty(area);
        view.render(area, &mut buf);
        let rendered: String = buf.content().iter().map(|cell| cell.symbol()).collect();
        assert!(rendered.contains("confirm stop"), "{rendered}");
        let repeat = KeyEvent::new_with_kind(stop.code, KeyModifiers::NONE, KeyEventKind::Repeat);
        assert!(matches!(view.handle_key(repeat), ViewAction::None));
        assert!(matches!(
            view.handle_key(key(KeyCode::Esc)),
            ViewAction::Redraw
        ));
        assert!(matches!(
            view.handle_key(key(KeyCode::Enter)),
            ViewAction::Emit(ViewEvent::OpenAgentTranscript { agent_id }) if agent_id == "a"
        ));

        view.handle_key(stop);
        view.handle_key(key(KeyCode::Down));
        assert!(matches!(view.handle_key(stop), ViewAction::Redraw));
        let visible = view.render_overview_lines(1);
        assert_eq!(visible.len(), 1);
        assert!(visible[0].to_string().contains("@b"));
        let first = board.members.get_mut("a").unwrap();
        first.model = "long ".repeat(32);
        first.workspace = "work ".repeat(32);
        view.sync_live_board(board.clone(), true);
        let small = Rect::new(0, 0, 48, 13);
        let mut buf = Buffer::empty(small);
        view.render(small, &mut buf);
        let screen: String = buf.content().iter().map(|cell| cell.symbol()).collect();
        assert!(screen.contains("@b"), "{screen}");
        assert!(matches!(
            view.handle_key(stop),
            ViewAction::Emit(ViewEvent::SidebarAgentCancel { agent_id }) if agent_id == "b"
        ));

        view.handle_key(stop);
        board.members.get_mut("b").unwrap().agent_id = Some("new".to_string());
        view.sync_live_board(board.clone(), true);
        assert!(matches!(view.handle_key(stop), ViewAction::Redraw));
        assert!(matches!(
            view.handle_key(key(KeyCode::Enter)),
            ViewAction::Emit(ViewEvent::SidebarAgentCancel { agent_id }) if agent_id == "new"
        ));

        view.handle_key(stop);
        board.members.get_mut("b").unwrap().state = FleetBoardMemberState::Done;
        view.sync_live_board(board, true);
        view.handle_key(stop);
        assert!(view.armed_stop.is_none());
    }

    #[tokio::test]
    async fn live_fleet_board_shows_long_post_lines_in_full() {
        let workspace = tempfile::tempdir().unwrap();
        let mut board_state = LiveFleetBoardState::default();
        board_state.apply_post(FleetBoardPost {
            seq: 1,
            author: "scout-a".to_string(),
            mentions: Vec::new(),
            channel: None,
            body: format!("{}status:\tfailed\u{1b}[2J lastword", "word ".repeat(80)),
            kind: FleetBoardPostKind::Message,
            created_at_ms: 1,
        });
        let mut view = FleetMissionsView::new(
            workspace.path().to_path_buf(),
            Locale::En,
            board_state,
            true,
        );
        view.tab = FleetBoardTab::Board;

        let area = Rect::new(0, 0, 100, 28);
        let mut buf = Buffer::empty(area);
        view.render(area, &mut buf);
        let rendered: String = buf.content().iter().map(|c| c.symbol()).collect();
        assert!(rendered.contains("lastword"), "{rendered}");
        assert!(!rendered.contains("status:failed"), "{rendered}");
        assert_eq!(board_text("a\tb\u{1b}[2J"), "a    b[2J");
    }

    #[tokio::test]
    async fn live_fleet_board_view_renders_overview_threads_and_board_filter() {
        let workspace = tempfile::tempdir().unwrap();
        let mut board_state = LiveFleetBoardState::default();
        board_state.apply_plan(FleetPlan {
            title: Some("0.10.5 Ship".to_string()),
            goal: Some(FleetPlanGoal {
                title: "Ship 0.10.5".to_string(),
                line: "Verify engine and TUI".to_string(),
            }),
            tasks: [("scout-a".to_string(), "Audit engine".to_string())]
                .into_iter()
                .collect(),
            threads: vec![FleetPlanThread {
                id: "t1".to_string(),
                title: "Verification".to_string(),
                goal: "All suites green".to_string(),
                tasks: vec!["scout-a".to_string()],
            }],
            updated_at_ms: 1,
        });
        board_state.apply_member(FleetBoardMemberCursor {
            name: "scout-a".to_string(),
            agent_id: Some("agent-1".to_string()),
            role: "explore".to_string(),
            model: "step-5".to_string(),
            workspace: "shared".to_string(),
            state: FleetBoardMemberState::Waiting,
            parked_on: Some("@mentions".to_string()),
            last_read_seq: 1,
            last_post_seq: 1,
            updated_at_ms: 2,
        });
        board_state.apply_post(FleetBoardPost {
            seq: 1,
            author: "coordinator".to_string(),
            mentions: vec!["scout-a".to_string()],
            channel: Some("ci".to_string()),
            body: "@scout-a inspect crates/engine".to_string(),
            kind: FleetBoardPostKind::Brief,
            created_at_ms: 3,
        });

        let mut view = FleetMissionsView::new(
            workspace.path().to_path_buf(),
            Locale::En,
            board_state,
            true,
        );
        assert_eq!(view.tab, FleetBoardTab::Overview);

        let area = Rect::new(0, 0, 100, 28);
        let mut buf = Buffer::empty(area);
        view.render(area, &mut buf);
        let rendered: String = buf
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect::<Vec<_>>()
            .join("");
        assert!(rendered.contains("Ship 0.10.5"), "{rendered}");
        assert!(rendered.contains("Verification"), "{rendered}");
        assert!(rendered.contains("@scout-a"), "{rendered}");
        assert!(rendered.contains("waiting for an @mention"), "{rendered}");
        let row = |view: &FleetMissionsView| {
            view.render_overview_lines(28)[..]
                .iter()
                .map(Line::to_string)
                .find(|line| line.contains("@scout-a"))
                .unwrap()
        };
        let mut member = view.live_board.members["scout-a"].clone();
        member.parked_on = Some("board".to_string());
        view.live_board.apply_member(member.clone());
        assert!(row(&view).contains("waiting for a board post"));
        member.parked_on = None;
        member.state = FleetBoardMemberState::Failed;
        view.live_board.apply_member(member.clone());
        assert!(row(&view).contains("failed"));
        member.state = FleetBoardMemberState::Stopped;
        view.live_board.apply_member(member.clone());
        assert!(row(&view).contains("stopped"));
        for (state, german) in [
            (FleetBoardMemberState::Working, "● arbeitet"),
            (FleetBoardMemberState::Waiting, "◐ wartet"),
            (FleetBoardMemberState::Done, "✓ fertig"),
            (FleetBoardMemberState::Stopped, "■ gestoppt"),
            (FleetBoardMemberState::Killed, "× zwangsweise beendet"),
        ] {
            member.state = state;
            assert_eq!(member_state_badge(&member, Locale::De).0, german);
        }

        let peek = view.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(matches!(
            peek,
            ViewAction::Emit(ViewEvent::OpenAgentTranscript { ref agent_id }) if agent_id == "agent-1"
        ));

        let _ = view.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(view.tab, FleetBoardTab::Board);
        let mut board_buf = Buffer::empty(area);
        view.render(area, &mut board_buf);
        let board_text: String = board_buf
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect::<Vec<_>>()
            .join("");
        assert!(board_text.contains("#1"), "{board_text}");
        assert!(board_text.contains("@coordinator"), "{board_text}");

        for seq in 2..=25 {
            view.live_board.apply_post(FleetBoardPost {
                seq,
                author: "scout-a".into(),
                mentions: Vec::new(),
                channel: None,
                body: format!("Peer update {seq} {}", "more ".repeat(24)),
                kind: FleetBoardPostKind::Message,
                created_at_ms: seq,
            });
        }
        let render = |view: &FleetMissionsView| {
            let mut buf = Buffer::empty(area);
            view.render(area, &mut buf);
            buf.content().iter().map(|c| c.symbol()).collect::<String>()
        };
        assert!(render(&view).contains("Peer update 25"));
        view.handle_key(KeyEvent::new(KeyCode::Home, KeyModifiers::NONE));
        assert!(render(&view).contains("@coordinator"));
        view.handle_key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE));
        assert!(render(&view).contains("Peer update 25"));

        let _ = view.handle_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE));
        assert!(view.board_filter.is_some());
    }
}
