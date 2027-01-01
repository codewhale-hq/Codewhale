use super::*;
use crate::tui::app::looks_like_slash_command_input;
use crate::tui::composer_chrome as chrome;
use crate::tui::shell_key_routing::{ShellBindingId, binding, display_chord};
use codewhale_ratatui::{KeyHint, KeyHints, NativeComposerPlan, Plane};

const SEND_KEY: u16 = 3;
const KEY_LIGHT: f32 = 0.26;
const GAP: u16 = 3;

fn command_keys(app: &App) -> Vec<KeyHint> {
    let words = |words: &str| {
        let mut letters = words.trim().chars();
        letters
            .next()
            .map(|first| first.to_uppercase().chain(letters).collect::<String>())
            .unwrap_or_default()
    };
    app.tr(MessageId::ComposerSlashMenuHint)
        .split('·')
        .filter_map(|hint| hint.split_once(':'))
        .map(|(key, does)| KeyHint::new(words(key), words(does)))
        .collect()
}

struct SendWords {
    text: String,
    comes_first: bool,
}

fn send_words(app: &App) -> SendWords {
    let runs = !app.slash_menu_hidden && looks_like_slash_command_input(&app.input);
    if runs && let Some(enter) = command_keys(app).into_iter().next() {
        return SendWords {
            text: enter.verb.into_owned(),
            comes_first: false,
        };
    }
    let waits = composer_submit_hint(app, false)
        .map(|hint| hint.text)
        .filter(|words| words.starts_with('↵'));
    SendWords {
        comes_first: waits.is_some(),
        text: waits.map_or_else(
            || app.tr(MessageId::OneSeaSend).into_owned(),
            |words| words.trim_start_matches('↵').trim().to_owned(),
        ),
    }
}

pub(super) fn submit(app: &App, area: Rect) -> Option<Rect> {
    let foot = chrome::foot(app, area)?;
    if foot.width < 12 {
        return None;
    }
    let mode = chrome::permission_words(app);
    let taken = mode.width() as u16 + GAP;
    let words = send_words(app);
    let whole = words.text.width() as u16 + 1 + SEND_KEY;
    let label = mode.split(" \u{00B7} ").next().unwrap_or_default().width() as u16 + GAP;
    let cut_anyway = taken + SEND_KEY > foot.width && label + whole <= foot.width;
    let width = if taken + whole <= foot.width
        || cut_anyway
        || (words.comes_first && whole <= foot.width)
    {
        whole
    } else {
        SEND_KEY
    };
    Some(Rect::new(foot.right() - width, foot.y, width, 1))
}

pub(crate) fn permission_room(app: &App, area: Rect) -> Option<Rect> {
    let foot = chrome::foot(app, area)?;
    let right = active_composer_submit_rect(app, area).map_or(foot.right(), |rect| {
        // The icon-only button already includes a leading space.
        let gap = u16::from(rect.width > SEND_KEY);
        rect.x.saturating_sub(gap).max(foot.x)
    });
    let room = right - foot.x;
    (room >= 8 || room == foot.width).then(|| Rect::new(foot.x, foot.y, room, 1))
}

impl ComposerWidget<'_> {
    pub(super) fn message_height(&self, width: u16) -> u16 {
        let available = self.max_height.max(1);
        let text = chrome::water(self.app, Rect::new(0, 0, width, available)).text;
        let frame = available - text.height;
        let menus = self.active_menu_reserved_rows();
        let limit = if menus > 0 {
            text.height.min(self.max_height_cap())
        } else {
            text.height
        }
        .max(1);
        let rows = codewhale_ratatui::native_composer_source_row_count(
            self.app.composer_display_input(),
            usize::from(text.width.max(1)),
            usize::from(limit),
        );
        let floor = match self.app.composer_density {
            ComposerDensity::Compact | ComposerDensity::Comfortable => 1,
            ComposerDensity::Spacious => 2,
        };
        let content = rows
            .saturating_add(menus)
            .clamp(floor, usize::from(limit).max(floor));
        (frame + (content as u16).min(text.height)).min(available)
    }

    fn picks_a_command(&self) -> bool {
        !self.slash_menu_entries.is_empty() && !self.app.is_history_search_active()
    }

    fn paint_ghost(&self, plan: &NativeComposerPlan, buf: &mut Buffer) {
        if self.app.input.is_empty() || self.active_menu_row_count() > 0 {
            return;
        }
        let (Some(ghost), Some(caret)) = (self.app.ghost(), plan.cursor) else {
            return;
        };
        let room = plan.geometry.text.right().saturating_sub(caret.x);
        let ghost = codewhale_tui_kit::ui_text::semantic_truncate(ghost, room.into());
        let style = Style::default().fg(self.app.ui_theme.text_soft);
        buf.set_stringn(caret.x, caret.y, &ghost, room.into(), style);
    }

    fn message_keys(&self) -> KeyHints {
        if self.picks_a_command() {
            return KeyHints::new(command_keys(self.app).into_iter().skip(1).collect());
        }
        if self.owns_focus() && self.active_menu_row_count() == 0 && self.app.teaches_ghost() {
            return KeyHints::new(vec![KeyHint::new(
                "Tab",
                self.app.tr(MessageId::ComposerHintAcceptSuggestion),
            )]);
        }
        let mut items = Vec::new();
        let new_here = !self
            .app
            .history
            .iter()
            .any(|cell| matches!(cell, HistoryCell::User { .. }));
        if self.owns_focus() && self.active_menu_row_count() == 0 {
            let focus = self.app.focus();
            let mut add = |id, label| {
                let key = binding(id);
                if key.focus.admits(focus) {
                    items.push(KeyHint::new(
                        display_chord(key.footer_chord),
                        self.app.tr(label),
                    ));
                }
            };
            if self.app.composer_display_input().is_empty() {
                if new_here && self.app.cloud_thread.is_none() {
                    add(
                        ShellBindingId::PermissionCycle,
                        MessageId::ConfigSectionPermissions,
                    );
                }
            } else if self.app.input.lines().count() > 2 {
                add(
                    ShellBindingId::ExternalEditor,
                    MessageId::ExtensionsActionEdit,
                );
            }
            if new_here && self.app.composer_display_input().is_empty() {
                items.push(KeyHint::new("/", self.app.tr(MessageId::OneSeaCommands)));
            }
        }
        KeyHints::new(items)
    }

    pub(super) fn message_plan(&self, area: Rect, buf: &mut Buffer) -> NativeComposerPlan {
        let app = self.app;
        let theme = crate::tui::ocean::frame_theme(app);
        let water = chrome::water(app, area);
        if chrome::paints_water(app) {
            crate::tui::shore::paint(app, &water, buf);
        }
        let frame = self.frame(false);
        let mut plan = frame.editor_plan(area, water.text);
        plan.paint_editor(buf);
        self.paint_ghost(&plan, buf);
        if self.active_menu_row_count() > 0 {
            let picked = menu_style::selected_row_bg_style().bg;
            for row in water.pool.rows() {
                let marker = buf.cell((water.text.x + 1, row.y));
                if marker.is_some_and(|cell| Some(cell.bg) == picked) {
                    crate::tui::shore::choose(row, buf, &theme);
                }
            }
        }
        let submit = active_composer_submit_rect(app, area);
        plan.geometry.submit = submit;
        let Some(foot) = water.foot else {
            return plan;
        };
        let muted = theme.fg(codewhale_ratatui::Role::Muted);
        let mode = chrome::permission_words(app);
        let after = permission_room(app, area).map_or(foot.x, |room| {
            let words = chrome::fit_permission_words(&mode, room.width.into());
            buf.set_string(room.x, room.y, &words, muted);
            room.x + words.width() as u16
        });
        if let Some(rect) = submit {
            let key = Rect {
                x: rect.right() - SEND_KEY,
                width: SEND_KEY,
                ..rect
            };
            if key.x > rect.x {
                let words = send_words(app).text;
                buf.set_stringn(rect.x, rect.y, &words, usize::from(key.x - rect.x), muted);
            }
            let ground = crate::tui::shore::lit(buf[(key.x, key.y)].bg, KEY_LIGHT, &theme);
            let (mark, lit) = if frame.ascii {
                ("[>]", Style::default())
            } else if let Some(ground) = ground {
                (" ↵ ", Style::default().bg(ground))
            } else if theme.plane_shows(Plane::Picked) {
                (" ↵ ", theme.plane(Plane::Picked))
            } else {
                ("[↵]", Style::default())
            };
            buf.set_stringn(key.x, key.y, mark, 3, frame.styles.submit.patch(lit));
        }
        let left = after + GAP;
        let right = submit.map_or(foot.right(), |rect| rect.x.saturating_sub(GAP));
        if right <= left {
            return plan;
        }
        let rest = Rect::new(left, foot.y, right - left, 1);
        let line = match (frame.top_title, frame.top_right, frame.hint) {
            (Some(mut title), _, Some(hint))
                if title.width() + hint.width() <= usize::from(rest.width) =>
            {
                title.spans.extend(hint.spans);
                Some(title)
            }
            (title, right, hint)
                if right.is_some()
                    || (self.active_menu_row_count() > 0 && !self.picks_a_command()) =>
            {
                right.or(hint).or(title)
            }
            _ => {
                let mut keys = self.message_keys();
                keys.items.retain(|key| {
                    key.keys.width() + 1 + key.verb.width() <= usize::from(rest.width)
                });
                keys.lines(rest.width, &theme).into_iter().next()
            }
        };
        if let Some(line) = line.filter(|line| line.width() <= usize::from(rest.width)) {
            line.right_aligned().render(rest, buf);
        }
        plan
    }
}
