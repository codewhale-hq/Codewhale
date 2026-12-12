use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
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
use codewhale_engine::fleet::ledger::FleetLedger;
use codewhale_engine::runtime_threads::{RuntimeThreadStore, manager::RuntimeThreadManagerConfig};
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
    Missions,
}

impl FleetBoardTab {
    fn next(self) -> Self {
        match self {
            Self::Overview => Self::Board,
            Self::Board => Self::Missions,
            Self::Missions => Self::Overview,
        }
    }

    fn prev(self) -> Self {
        match self {
            Self::Overview => Self::Missions,
            Self::Board => Self::Overview,
            Self::Missions => Self::Board,
        }
    }
}

struct Mission {
    id: String,
    name: String,
    status: FleetRunStatus,
    tasks: Vec<String>,
}

fn board(workspace: &Path, run_id: &str) -> anyhow::Result<String> {
    let runtime_dir = RuntimeThreadManagerConfig::from_task_data_dir(
        codewhale_engine::task_manager::default_tasks_dir(),
    )
    .data_dir;
    let Some(store) = RuntimeThreadStore::open_read_only(runtime_dir)? else {
        return Ok("No messages in this mission.".into());
    };
    let rows = store.recent_mission_mail(workspace, run_id, 50)?;
    if rows.is_empty() {
        return Ok("No messages in this mission.".into());
    }
    Ok(rows
        .into_iter()
        .map(|row| {
            let mail = row.envelope;
            let summary: String = mail
                .summary
                .chars()
                .filter(|ch| *ch == '\n' || !ch.is_control())
                .collect();
            format!(
                "{} · {} · {:?}\n{}",
                row.sequence,
                label(&mail.sender.display_label),
                mail.status,
                summary
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n"))
}

fn label(text: &str) -> String {
    text.chars()
        .filter(|ch| !ch.is_control())
        .take(160)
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

fn missions(workspace: &Path) -> anyhow::Result<Vec<Mission>> {
    let state = FleetLedger::inspect_existing_state(workspace)?;
    let mut runs: Vec<_> = state.runs.values().collect();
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
    Ok(runs
        .into_iter()
        .take(100)
        .map(|run| {
            let tasks = run
                .task_specs
                .iter()
                .map(|task| {
                    let key = format!("{}:{}", run.id.0, task.id);
                    let task_state = state.tasks.get(&key);
                    let receipt = state.receipts.get(&key);
                    let progress = task_state.map_or_else(
                        || "Unrecorded".to_owned(),
                        |row| format!("{:?}", row.status),
                    );
                    let result = receipt.map_or_else(String::new, |row| {
                        format!(" · {:?} · {} artifacts", row.result, row.artifacts.len())
                    });
                    let session = receipt
                        .and_then(|row| row.saved_session_id.as_deref())
                        .map_or_else(String::new, |id| format!(" · {}", label(id)));
                    format!("{} · {progress}{result}{session}", label(&task.name))
                })
                .collect();
            Mission {
                id: run.id.0.clone(),
                name: label(&run.name),
                status: status(run),
                tasks,
            }
        })
        .collect())
}

fn member_state_badge(state: FleetBoardMemberState) -> (&'static str, ratatui::style::Color) {
    match state {
        FleetBoardMemberState::Working => ("● working", palette::WHALE_ACTION),
        FleetBoardMemberState::Waiting => ("◐ waiting", palette::TEXT_MUTED),
        FleetBoardMemberState::Done => ("✓ done", palette::STATUS_SUCCESS),
        FleetBoardMemberState::Stopped => ("■ stopped", palette::STATUS_WARNING),
        FleetBoardMemberState::Killed => ("× killed", palette::STATUS_ERROR),
    }
}

pub(crate) struct FleetMissionsView {
    workspace: PathBuf,
    locale: Locale,
    live_board: LiveFleetBoardState,
    fleet_mode_active: bool,
    tab: FleetBoardTab,
    overview_selected: usize,
    armed_stop: Option<String>,
    board_scroll: usize,
    board_filter: Option<String>,
    missions: Vec<Mission>,
    selected: usize,
    pending: Option<oneshot::Receiver<anyhow::Result<Vec<Mission>>>>,
    pending_board: Option<(String, oneshot::Receiver<anyhow::Result<String>>)>,
    error: Option<String>,
}

impl FleetMissionsView {
    pub(crate) fn new(
        workspace: PathBuf,
        locale: Locale,
        live_board: LiveFleetBoardState,
        fleet_mode_active: bool,
    ) -> Self {
        let tab = if !live_board.is_empty() || fleet_mode_active {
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
            board_scroll: 0,
            board_filter: None,
            missions: Vec::new(),
            selected: 0,
            pending: None,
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
        self.board_scroll = 0;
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
        let (send, receive) = oneshot::channel();
        tokio::task::spawn_blocking(move || {
            let _ = send.send(missions(&workspace));
        });
        self.pending = Some(receive);
    }

    fn open_board(&mut self) {
        if self.pending_board.is_some() {
            return;
        }
        let Some(mission) = self.missions.get(self.selected) else {
            return;
        };
        let workspace = self.workspace.clone();
        let run_id = mission.id.clone();
        let (send, receive) = oneshot::channel();
        tokio::task::spawn_blocking(move || {
            let _ = send.send(board(&workspace, &run_id));
        });
        self.pending_board = Some((format!("{} · Board", mission.name), receive));
    }

    fn render_tab_bar(&self) -> Line<'static> {
        let tabs = [
            (FleetBoardTab::Overview, "1 Overview"),
            (
                FleetBoardTab::Board,
                if self.live_board.posts.is_empty() {
                    "2 Board"
                } else {
                    "2 Board ●"
                },
            ),
            (FleetBoardTab::Missions, "3 Missions"),
        ];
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
                    title.to_string(),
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
        let (badge, badge_color) = member_state_badge(member.state);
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
            Span::styled(badge.to_string(), Style::default().fg(badge_color)),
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

    fn render_board_lines(&self) -> Vec<Line<'static>> {
        let posts = self.filtered_posts();
        if posts.is_empty() {
            return vec![Line::styled(
                if self.board_filter.is_some() {
                    "No board messages match this filter. Press f to cycle filters."
                } else {
                    "No messages on the live Fleet board yet."
                },
                Style::default().fg(palette::TEXT_MUTED),
            )];
        }
        let mut lines = Vec::new();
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
            lines.push(Line::from(header));
            for body_line in post.body.lines() {
                lines.push(Line::styled(
                    format!("  {}", label(body_line)),
                    Style::default().fg(palette::TEXT_PRIMARY),
                ));
            }
            lines.push(Line::from(""));
        }
        lines
    }
}

impl ModalView for FleetMissionsView {
    fn kind(&self) -> ModalKind {
        ModalKind::FleetMissions
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn set_locale(&mut self, locale: Locale) {
        self.locale = locale;
    }

    fn handle_key(&mut self, key: KeyEvent) -> ViewAction {
        if key.kind == KeyEventKind::Release
            || (key.kind == KeyEventKind::Repeat
                && matches!(key.code, KeyCode::Char('c') | KeyCode::Enter))
        {
            return ViewAction::None;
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
            KeyCode::Esc => return ViewAction::Close,
            KeyCode::Tab | KeyCode::Right => {
                self.tab = self.tab.next();
                return ViewAction::Redraw;
            }
            KeyCode::BackTab | KeyCode::Left => {
                self.tab = self.tab.prev();
                return ViewAction::Redraw;
            }
            KeyCode::Char('1') => {
                self.tab = FleetBoardTab::Overview;
                return ViewAction::Redraw;
            }
            KeyCode::Char('2') => {
                self.tab = FleetBoardTab::Board;
                return ViewAction::Redraw;
            }
            KeyCode::Char('3') => {
                self.tab = FleetBoardTab::Missions;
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
            FleetBoardTab::Board => match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    self.board_scroll = self.board_scroll.saturating_sub(1);
                    ViewAction::Redraw
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    self.board_scroll = self.board_scroll.saturating_add(1);
                    ViewAction::Redraw
                }
                KeyCode::PageUp => {
                    self.board_scroll = self.board_scroll.saturating_sub(8);
                    ViewAction::Redraw
                }
                KeyCode::PageDown => {
                    self.board_scroll = self.board_scroll.saturating_add(8);
                    ViewAction::Redraw
                }
                KeyCode::Home | KeyCode::Char('g') => {
                    self.board_scroll = 0;
                    ViewAction::Redraw
                }
                KeyCode::End | KeyCode::Char('G') => {
                    self.board_scroll = self.render_board_lines().len().saturating_sub(1);
                    ViewAction::Redraw
                }
                KeyCode::Char('f') => {
                    self.cycle_board_filter();
                    ViewAction::Redraw
                }
                _ => ViewAction::None,
            },
            FleetBoardTab::Missions => {
                if let Some(motion) = codewhale_tui_kit::list_nav::motion(&key)
                    && let Some(row) = codewhale_tui_kit::list_nav::apply(
                        self.selected,
                        self.missions.len(),
                        8,
                        motion,
                    )
                {
                    self.selected = row;
                    return ViewAction::Redraw;
                }
                match key.code {
                    KeyCode::Char('r') => {
                        self.refresh();
                        ViewAction::Redraw
                    }
                    KeyCode::Char('b') => {
                        self.open_board();
                        ViewAction::Redraw
                    }
                    KeyCode::Enter => {
                        self.missions
                            .get(self.selected)
                            .map_or(ViewAction::None, |mission| {
                                ViewAction::Emit(ViewEvent::OpenTextPager {
                                    title: mission.name.clone(),
                                    content: format!(
                                        "{} · {:?}\n\n{}",
                                        label(&mission.id),
                                        mission.status,
                                        mission.tasks.join("\n")
                                    ),
                                })
                            })
                    }
                    _ => ViewAction::None,
                }
            }
        }
    }

    fn tick(&mut self) -> ViewAction {
        if let Some((title, pending)) = self.pending_board.as_mut() {
            let result = match pending.try_recv() {
                Ok(result) => result,
                Err(oneshot::error::TryRecvError::Empty) => return ViewAction::None,
                Err(error) => Err(error.into()),
            };
            let title = title.clone();
            self.pending_board = None;
            return ViewAction::Emit(ViewEvent::OpenTextPager {
                title,
                content: result.unwrap_or_else(|error| label(&error.to_string())),
            });
        }
        let Some(pending) = self.pending.as_mut() else {
            return ViewAction::None;
        };
        let result = match pending.try_recv() {
            Ok(result) => result,
            Err(oneshot::error::TryRecvError::Empty) => return ViewAction::None,
            Err(error) => Err(error.into()),
        };
        self.pending = None;
        match result {
            Ok(rows) => {
                let previous = self.missions.get(self.selected);
                self.selected = previous
                    .and_then(|run| rows.iter().position(|row| row.id == run.id))
                    .unwrap_or(0);
                self.missions = rows;
                self.error = None;
            }
            Err(error) => self.error = Some(label(&error.to_string())),
        }
        ViewAction::Redraw
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        let popup = centered_modal_area(area, 98, 26, 44, 11);
        let (inner, _) = render_rounded_modal(area, popup, buf, SurfaceFrame::new("Fleet Board"));
        let confirm_stop = [ActionHint::new(
            "c/Enter",
            tr(self.locale, MessageId::WorkSurfaceStopConfirmHint),
        )];
        let hints_overview = [
            ActionHint::new("Tab/1-3", "Switch tab"),
            ActionHint::new("↑/↓", tr(self.locale, MessageId::PickerActionMove)),
            ActionHint::new("Enter", "Peek"),
            ActionHint::new("c", tr(self.locale, MessageId::SidebarStopControl)),
            ActionHint::new("Esc", tr(self.locale, MessageId::SessionsActionClose)),
        ];
        let hints_board = [
            ActionHint::new("Tab/1-3", "Switch tab"),
            ActionHint::new("↑/↓", "Scroll"),
            ActionHint::new("f", "Filter"),
            ActionHint::new("Esc", tr(self.locale, MessageId::SessionsActionClose)),
        ];
        let hints_missions = [
            ActionHint::new("Tab/1-3", "Switch tab"),
            ActionHint::new("↑/↓", tr(self.locale, MessageId::PickerActionMove)),
            ActionHint::new("Enter", "Tasks"),
            ActionHint::new("b", "Board"),
            ActionHint::new("r", "Refresh"),
            ActionHint::new("Esc", tr(self.locale, MessageId::SessionsActionClose)),
        ];
        let hints: &[ActionHint] = match self.tab {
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
                let all = self.render_board_lines();
                let max_scroll = all.len().saturating_sub(usize::from(body_area.height));
                let offset = self.board_scroll.min(max_scroll);
                all.into_iter()
                    .skip(offset)
                    .take(body_area.height.into())
                    .collect()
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
                } else if self.missions.len() == 1
                    || (self.selected == 0
                        && self
                            .missions
                            .iter()
                            .filter(|row| is_open(&row.status))
                            .count()
                            == 1)
                {
                    let mission = &self.missions[self.selected];
                    std::iter::once(Line::from(format!(
                        "{} · {:?}",
                        mission.name, mission.status
                    )))
                    .chain(mission.tasks.iter().map(|task| Line::from(task.as_str())))
                    .take(body_area.height.into())
                    .collect()
                } else {
                    let offset = self
                        .selected
                        .saturating_sub(usize::from(body_area.height).saturating_sub(1));
                    self.missions
                        .iter()
                        .enumerate()
                        .skip(offset)
                        .take(body_area.height.into())
                        .map(|(index, row)| {
                            let (mark, color) = if index == self.selected {
                                ("›", palette::WHALE_ACTION)
                            } else {
                                (" ", palette::TEXT_MUTED)
                            };
                            Line::styled(
                                format!(
                                    "{mark} {} · {:?} · {} tasks",
                                    row.name,
                                    row.status,
                                    row.tasks.len()
                                ),
                                Style::default().fg(color),
                            )
                        })
                        .collect()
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

    #[test]
    fn a_mission_read_does_not_create_a_ledger() {
        let workspace = tempfile::tempdir().unwrap();
        assert!(missions(workspace.path()).unwrap().is_empty());
        assert!(!workspace.path().join(".codewhale").exists());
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
        assert!(rendered.contains("waiting"), "{rendered}");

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

        let _ = view.handle_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE));
        assert!(view.board_filter.is_some());
    }
}
