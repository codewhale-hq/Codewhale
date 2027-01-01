use std::time::Duration;

use codewhale_engine::tools::subagent::SubAgentStatus;
use codewhale_localization::MessageId;
use codewhale_ratatui::{LivingWhale, Look, MotionMode, Paint, Role, WhalePose};
use codewhale_tui_kit::ui_text::truncate_line_to_width;
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Style},
};
use unicode_width::UnicodeWidthStr;

use crate::tui::{
    agent_details::safe_agent_display_name,
    app::{AgentCurrentActivityStatus as Status, App},
    underwater::ambient_life_motion_enabled,
    widgets::tool_card::{family_label, tool_family_for_name},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Animal {
    Ray,
    Jelly,
    Squid,
    Angler,
}

impl Animal {
    fn at(depth: f32) -> Self {
        if depth >= 0.8 {
            Self::Angler
        } else if depth >= 0.55 {
            Self::Squid
        } else if depth >= 0.25 {
            Self::Jelly
        } else {
            Self::Ray
        }
    }

    fn form(self, pulse: bool) -> [&'static str; 3] {
        match (self, pulse) {
            (Self::Ray, false) => ["     ⡠⠔⠒⡄", "⠤⣀⣀⣀⣴⣯⣶⣤⣌⠓⢤⡀", "    ⠙⠻⣄⣀⠉⠉⠁"],
            (Self::Ray, true) => ["   ⢀⡠⠔⠊⠉⡆", "⣀⣠⠤⠼⣷⣤⣶⣤⣌⡓⢤⡀", "     ⠙⢦⣀⣀⠉⠁"],
            (Self::Jelly, false) => ["  ⢀⡴⠚⠉⠉⠓⢦⡀", "  ⠘⡯⠶⣞⣳⠶⢽⠃", "  ⠈⢧⢀⡇⢸⡀⡼"],
            (Self::Jelly, true) => ["   ⣠⠖⠒⠲⣄", "  ⢸⣇⣀⡇⢸⣀⣸⡇", "  ⢠⠏⢸⡀⢀⡇⠹⡄"],
            (Self::Squid, false) => ["   ⢀⣠⣤⣶⣦⠤⠤⠤⠤", "⠐⠶⣯⣭⣤⣤⣴⡿⣟⠛⢦⡀", "       ⠙⠦⣀⣀⡀"],
            (Self::Squid, true) => ["   ⢀⣠⣤⣶⣦⠤⣄⣀⡴", "⠈⠶⣯⣭⣤⣤⣴⡿⢿⣄⣀⡀", "       ⠈⠢⣀⡠⠔"],
            (Self::Angler, false) => ["  ⡠⠒⠒⢦⡀", "  ⠿⢀⣴⠟⢿⣶⣄⡀⣠⡆", "    ⠻⣶⣿⡿⠿⠋⠙⠆"],
            (Self::Angler, true) => [" ⢀⠔⠒⠒⢦⡀", " ⠿ ⢀⣴⠟⢿⣶⣄⣠⡴⠁", "    ⠻⣶⣿⡿⠿⠋⠙⠦"],
        }
    }
}

struct Calf {
    label: String,
    waiting: bool,
}

fn calf(app: &App, id: &str) -> Option<Calf> {
    let meta = app.agent_progress_meta.get(id);
    let activity = meta.and_then(|meta| meta.current_activity.as_ref());
    let cached = app.subagent_cache.iter().find(|a| a.agent_id == id);
    if cached.is_some_and(|a| !matches!(a.status, SubAgentStatus::Running)) {
        return None;
    }
    let status = activity
        .map(|a| a.status)
        .or_else(|| cached.and_then(|a| a.worker_status).map(Into::into))
        .unwrap_or(Status::Running);
    let tool = activity
        .and_then(|a| a.current_tool.as_deref())
        .or_else(|| meta.and_then(|m| m.current_tool.as_deref()));
    let action = match status {
        Status::Queued | Status::Starting => app.tr(MessageId::AgentStatusPending),
        Status::Waiting => app.tr(MessageId::WhaleStateWaiting),
        Status::ModelWait => app.tr(MessageId::OneSeaWaitingModel),
        Status::Running | Status::RunningTool => match tool {
            Some(tool) => family_label(tool_family_for_name(tool), app.ui_locale),
            None => app.tr(MessageId::AgentStatusRunning),
        },
        _ => return None,
    };
    let name = truncate_line_to_width(&safe_agent_display_name(app, id), 11);
    Some(Calf {
        label: format!("{name} · {}", truncate_line_to_width(&action, 15)),
        waiting: !matches!(status, Status::Running | Status::RunningTool),
    })
}

fn pod(app: &App, limit: usize) -> impl Iterator<Item = Calf> + '_ {
    let mut ids = app
        .subagent_cache
        .iter()
        .filter(|a| matches!(a.status, SubAgentStatus::Running))
        .map(|a| a.agent_id.as_str())
        .chain(app.agent_progress.keys().map(String::as_str))
        .collect::<Vec<_>>();
    ids.sort_unstable();
    ids.dedup();
    ids.into_iter().filter_map(|id| calf(app, id)).take(limit)
}

pub(super) struct Scene {
    time: Duration,
    animal: Option<(Rect, Animal)>,
    pod: Vec<(Rect, Calf)>,
}

impl Scene {
    pub(super) fn place(app: &App, look: &Look, buf: &Buffer) -> Option<Self> {
        if look.sea.is_none()
            || look.theme.ascii()
            || app.launch.visible
            || !ambient_life_motion_enabled(app)
            || app.viewport.transcript_selection.is_active()
        {
            return None;
        }
        let (time, depth) = app.shore.wildlife()?;
        let area = app.viewport.last_transcript_area?.intersection(buf.area);
        if area.width < 40 || area.height < 6 {
            return None;
        }
        let mut bottom = area.bottom().saturating_sub(1);
        let mut berth = |width: u16, height: u16| {
            let x = area.right().checked_sub(width + 3)?;
            if x < area.x + area.width / 2 {
                return None;
            }
            let top = (area.y + 1..=bottom.checked_sub(height)?)
                .rev()
                .find(|&y| {
                    let clear = Rect::new(x - 2, y - 1, width + 3, height + 2);
                    !app.viewport
                        .ocean_semantic_surfaces
                        .iter()
                        .any(|other| clear.intersects(*other))
                        && clear.positions().all(|p| {
                            let cell = &buf[p];
                            cell.symbol() == " "
                                && cell.modifier.is_empty()
                                && cell.diff_option == ratatui::buffer::CellDiffOption::None
                        })
                })?;
            bottom = top.saturating_sub(1);
            Some(Rect::new(x, top, width, height))
        };
        let limit = if area.width < 90 {
            1
        } else if area.height < 28 {
            2
        } else {
            3
        };
        let pod = pod(app, limit)
            .filter_map(|calf| {
                let width = (calf.label.width() as u16).max(10);
                berth(width, 5).map(|at| (at, calf))
            })
            .collect();
        let animal = berth(14, 3).map(|at| (at, Animal::at(depth)));
        Some(Self { time, animal, pod })
    }

    pub(super) fn draw(self, look: &Look, buf: &mut Buffer) {
        let t = self.time.as_secs_f32();
        let accent = look.theme.color(Role::Accent).unwrap_or(Color::Cyan);
        let ink = |bg, intensity| match (bg, accent) {
            (Color::Rgb(..), Color::Rgb(..)) => {
                codewhale_ratatui::color::mix_oklab(bg, accent, intensity)
            }
            _ => accent,
        };
        if let Some((at, animal)) = self.animal {
            let dx = (1.0 + (t * 0.44).sin()).round() as u16;
            let form = animal.form((t * 1.6).sin() > 0.0);
            for (line, chars) in form.into_iter().enumerate() {
                for (col, ch) in chars.chars().enumerate().filter(|(_, c)| *c != ' ') {
                    let cell = &mut buf[(at.x + dx + col as u16, at.y + line as u16)];
                    let strength = if animal == Animal::Angler && ch == '⠿' {
                        0.8 + 0.12 * t.sin()
                    } else {
                        0.47
                    };
                    let fg = ink(cell.bg, strength);
                    cell.set_char(ch).set_fg(fg);
                }
            }
        }
        for (i, (at, calf)) in self.pod.into_iter().enumerate() {
            let phase = t * 0.6 + i as f32 * 2.1;
            let pose = if calf.waiting {
                WhalePose::resting(phase)
            } else {
                WhalePose::swimming(phase)
            };
            let body = Rect::new(at.x + (at.width - 10) / 2, at.y, 10, 4);
            LivingWhale::new(&look.coat)
                .clock(self.time, MotionMode::Full)
                .pose(pose)
                .paint(body, buf, &look.theme);
            let y = at.bottom() - 1;
            let color = ink(buf[(at.x, y)].bg, 0.88);
            buf.set_stringn(
                at.x,
                y,
                calf.label,
                usize::from(at.width),
                Style::default().fg(color),
            );
        }
    }
}
