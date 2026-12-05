use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::Style,
    text::Line,
    widgets::{Paragraph, Widget, Wrap},
};
use tokio::sync::oneshot;

use super::{
    ActionHint, ModalKind, ModalView, SurfaceFrame, ViewAction, ViewEvent, centered_modal_area,
    render_modal_footer, render_rounded_modal,
};
use codewhale_engine::fleet::ledger::FleetLedger;
use codewhale_engine::runtime_threads::{RuntimeThreadStore, manager::RuntimeThreadManagerConfig};
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_palette as palette;
use codewhale_protocol::fleet::FleetRunStatus;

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

pub(crate) struct FleetMissionsView {
    workspace: PathBuf,
    locale: Locale,
    missions: Vec<Mission>,
    selected: usize,
    pending: Option<oneshot::Receiver<anyhow::Result<Vec<Mission>>>>,
    pending_board: Option<(String, oneshot::Receiver<anyhow::Result<String>>)>,
    error: Option<String>,
}

impl FleetMissionsView {
    pub(crate) fn new(workspace: PathBuf, locale: Locale) -> Self {
        let mut view = Self {
            workspace,
            locale,
            missions: Vec::new(),
            selected: 0,
            pending: None,
            pending_board: None,
            error: None,
        };
        view.refresh();
        view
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
        if let Some(motion) = codewhale_tui_kit::list_nav::motion(&key)
            && let Some(row) =
                codewhale_tui_kit::list_nav::apply(self.selected, self.missions.len(), 8, motion)
        {
            self.selected = row;
            return ViewAction::Redraw;
        }
        match key.code {
            KeyCode::Esc => ViewAction::Close,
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
        let popup = centered_modal_area(area, 94, 23, 38, 9);
        let (inner, _) = render_rounded_modal(area, popup, buf, SurfaceFrame::new("Fleet"));
        let hints = [
            ActionHint::new("↑/↓", tr(self.locale, MessageId::PickerActionMove)),
            ActionHint::new("Enter", "Tasks"),
            ActionHint::new("b", "Board"),
            ActionHint::new("r", "Refresh"),
            ActionHint::new("Esc", tr(self.locale, MessageId::SessionsActionClose)),
        ];
        let content = render_modal_footer(inner, buf, &hints);
        let lines: Vec<Line<'_>> = if let Some(error) = self.error.as_deref() {
            vec![Line::from(error)]
        } else if self.pending_board.is_some() {
            vec![Line::from("Loading board…")]
        } else if self.missions.is_empty() {
            vec![Line::from(if self.pending.is_some() {
                "Loading missions…"
            } else {
                "No missions in this workspace. Run codewhale fleet run <task-file> to start one."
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
            .take(content.height.into())
            .collect()
        } else {
            let offset = self
                .selected
                .saturating_sub(usize::from(content.height).saturating_sub(1));
            self.missions
                .iter()
                .enumerate()
                .skip(offset)
                .take(content.height.into())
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
        };
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .render(content, buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mission_read_does_not_create_a_ledger() {
        let workspace = tempfile::tempdir().unwrap();
        assert!(missions(workspace.path()).unwrap().is_empty());
        assert!(!workspace.path().join(".codewhale").exists());
    }
}
