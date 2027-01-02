//! The band behind what the person wrote, on every theme. The sea changes color
//! with context and with depth, so the band is lifted from the ground each row
//! really has.

use codewhale_ratatui::{
    Look, Plane, Role,
    color::{contrast_ratio, mix_oklab, relative_luminance},
};
use ratatui::{
    buffer::{Buffer, Cell},
    layout::Rect,
    style::Color,
};

use crate::tui::{app::App, history::HistoryCell};

/// Luminance ratio between the band and the ground around it. A light page
/// needs less for the same step.
const BAND_ON_DARK: f32 = 1.35;
const BAND_ON_LIGHT: f32 = 1.22;
const TEXT_CONTRAST: f32 = 4.5;

pub(in crate::tui) struct Yours {
    cells: Vec<((u16, u16), Cell)>,
    /// The page where the terminal paints it and the cell holds no color.
    ground: Color,
    /// The mark beside the message. The band takes its hue from it.
    rail: Color,
}

fn rows(app: &App) -> Vec<Rect> {
    let Some(area) = app.viewport.last_transcript_area else {
        return Vec::new();
    };
    let meta = app.viewport.transcript_cache.line_meta();
    let padding = app.viewport.last_transcript_padding_top;
    let wrote = |row: u16| {
        let line = usize::from(row).checked_sub(padding)? + app.viewport.last_transcript_top;
        let (rendered, _) = meta.get(line)?.cell_line()?;
        let cell = app.cell_at_virtual_index(app.original_cell_index_for_rendered(rendered))?;
        matches!(cell, HistoryCell::User { .. } | HistoryCell::Answer { .. }).then_some(())
    };
    (0..area.height)
        .filter(|&row| wrote(row).is_some())
        .map(|row| Rect::new(area.x, area.y + row, area.width, 1))
        .chain(app.viewport.pinned_prompt_area)
        .collect()
}

/// Lets the theme paint its page behind the person's messages. Keeps their
/// text, so no passing fish is drawn over it. A terminal that owns its ground
/// lends the color it reported; one that reports none keeps the plain rail.
pub(in crate::tui) fn open(app: &App, look: &Look, buf: &mut Buffer) -> Option<Yours> {
    if !app.view_stack.is_empty() || app.agent_focus.is_some() {
        return None;
    }
    let page = match app.background_color_override {
        Some(_) => app.ui_theme.surface_bg,
        None => look.theme.bg(Role::Background).bg.unwrap_or(Color::Reset),
    };
    let ground = codewhale_palette::effective_surface(page, app.viewport.detected_background)?;
    let band = look.theme.plane_color(Plane::Yours);
    let mut cells = Vec::new();
    for at in rows(app).into_iter().flat_map(Rect::positions) {
        let Some(cell) = buf.cell_mut(at) else {
            continue;
        };
        // A selection or a hover keeps its own ground.
        if cell.bg == page
            || Some(cell.bg) == band
            || cell.bg == codewhale_palette::SURFACE_ELEVATED
        {
            cells.push(((at.x, at.y), cell.clone()));
            cell.set_bg(page);
        }
    }
    let rail = codewhale_palette::adapt_fg_for_theme(
        codewhale_palette::WHALE_ACTION,
        app.theme_id,
        &app.ui_theme,
    );
    Some(Yours {
        cells,
        ground,
        rail,
    })
}

impl Yours {
    pub(in crate::tui) fn lift(self, look: &Look, buf: &mut Buffer) {
        let text = look.theme.color(Role::Foreground);
        // One strength for a whole row, so uneven light stays smooth in it.
        let mut row = None;
        for (at, mut cell) in self.cells {
            let water = match buf[at].bg {
                Color::Rgb(..) => buf[at].bg,
                _ => self.ground,
            };
            let (hue, amount) = match row {
                Some((y, lift)) if y == at.1 => lift,
                _ => lift(water, self.rail, text),
            };
            row = Some((at.1, (hue, amount)));
            cell.set_bg(mix_oklab(water, hue, amount));
            buf[at] = cell;
        }
    }
}

fn lift(water: Color, rail: Color, text: Option<Color>) -> (Color, f32) {
    let (step_up, pole) = match relative_luminance(water) {
        Some(light) if light > 0.35 => (BAND_ON_LIGHT, Color::Rgb(0, 0, 0)),
        _ => (BAND_ON_DARK, Color::Rgb(255, 255, 255)),
    };
    let hue = match rail {
        Color::Rgb(..) => rail,
        _ => pole,
    };
    // Text that is already faint on this ground must only not get fainter.
    let floor = text
        .and_then(|text| contrast_ratio(text, water))
        .map_or(TEXT_CONTRAST, |ratio| ratio.min(TEXT_CONTRAST));
    let mut amount = 0.0;
    for step in 1..=18u8 {
        let next = f32::from(step) * 0.04;
        let lifted = mix_oklab(water, hue, next);
        if text
            .and_then(|text| contrast_ratio(text, lifted))
            .is_some_and(|ratio| ratio < floor)
        {
            break;
        }
        amount = next;
        if contrast_ratio(lifted, water).is_some_and(|ratio| ratio >= step_up) {
            break;
        }
    }
    (hue, amount)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::test_support::{test_app_with_options, test_tui_options};
    use codewhale_palette::{SELECTABLE_THEMES, ThemeId};
    use codewhale_ratatui::{Caps, color::ColorDepth, detect::Appearance};

    fn wrote(theme: ThemeId, terminal: Option<Color>) -> (App, Buffer) {
        let mut app = test_app_with_options(test_tui_options("."));
        app.theme_id = theme;
        app.ui_theme = theme.ui_theme();
        app.viewport.detected_background = terminal;
        app.viewport.ocean_caps = Some(Caps {
            depth: ColorDepth::TrueColor,
            ascii: false,
            appearance: Appearance::Dark,
        });
        for content in ["first", "second"] {
            app.add_message(HistoryCell::User {
                content: content.into(),
            });
            app.add_message(HistoryCell::Assistant {
                content: "reply".into(),
                streaming: false,
            });
        }
        let area = Rect::new(0, 0, 30, 20);
        app.viewport.transcript_cache.ensure(
            &app.history,
            &app.history_revisions,
            area.width,
            app.transcript_render_options(),
        );
        app.viewport.last_transcript_area = Some(area);
        let mut buf = Buffer::empty(area);
        for (y, line) in (0..area.height).zip(app.viewport.transcript_cache.lines()) {
            buf.set_line(0, y, line, area.width);
        }
        (app, buf)
    }

    fn row_of(buf: &Buffer, text: &str) -> u16 {
        (0..buf.area.height)
            .find(|&y| {
                (0..buf.area.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
                    .contains(text)
            })
            .unwrap_or_else(|| panic!("{text} is drawn"))
    }

    #[test]
    fn every_message_the_person_wrote_stands_out_on_every_theme() {
        let terminals = [Color::Rgb(18, 18, 18), Color::Rgb(250, 250, 248)];
        let mut checked = 0;
        for &theme in SELECTABLE_THEMES {
            for terminal in terminals {
                let (app, mut buf) = wrote(theme, Some(terminal));
                let look = Look::new(crate::tui::ocean::frame_theme(&app));
                let page = look.theme.bg(Role::Background).bg.unwrap_or(Color::Reset);
                let page = codewhale_palette::effective_surface(page, Some(terminal)).unwrap();
                let text = look.theme.color(Role::Foreground);
                // A dark theme is not chosen on a light terminal, or the reverse.
                if text
                    .and_then(|text| contrast_ratio(text, page))
                    .is_some_and(|ratio| ratio < TEXT_CONTRAST)
                {
                    continue;
                }
                checked += 1;
                let yours = open(&app, &look, &mut buf).expect("a known ground");
                yours.lift(&look, &mut buf);
                for text in ["first", "second"] {
                    let y = row_of(&buf, text);
                    for x in [0, 10, 29] {
                        let band = buf[(x, y)].bg;
                        let ratio = contrast_ratio(band, page).expect("a painted band");
                        assert!(
                            ratio >= 1.15,
                            "{theme:?} on {terminal:?}: {text} at {ratio}"
                        );
                    }
                }
                let reply = row_of(&buf, "reply");
                assert!(
                    !matches!(buf[(10, reply)].bg, Color::Rgb(..)),
                    "{theme:?}: a reply has no band"
                );
            }
        }
        assert!(checked >= SELECTABLE_THEMES.len(), "{checked} pairs");
    }

    #[test]
    fn the_band_follows_the_water_and_keeps_its_text_readable() {
        let (app, mut buf) = wrote(ThemeId::Underwater, None);
        let look = Look::new(crate::tui::ocean::frame_theme(&app));
        let text = look.theme.color(Role::Foreground).unwrap();
        let yours = open(&app, &look, &mut buf).unwrap();
        let (first, second) = (row_of(&buf, "first"), row_of(&buf, "second"));
        let waters = [Color::Rgb(19, 52, 92), Color::Rgb(5, 20, 34)];
        for (y, water) in [(first, waters[0]), (second, waters[1])] {
            for x in 0..30 {
                buf[(x, y)].set_bg(water).set_symbol("~");
            }
        }
        yours.lift(&look, &mut buf);
        assert_eq!(
            (row_of(&buf, "first"), row_of(&buf, "second")),
            (first, second)
        );
        for (y, water) in [(first, waters[0]), (second, waters[1])] {
            let band = buf[(20, y)].bg;
            assert_eq!(buf[(20, y)].symbol(), " ", "nothing swims over a message");
            assert!(contrast_ratio(band, water).unwrap() >= BAND_ON_DARK);
            assert!(contrast_ratio(text, band).unwrap() >= TEXT_CONTRAST);
        }
        assert_ne!(buf[(20, first)].bg, buf[(20, second)].bg);
    }

    #[test]
    fn a_terminal_that_reports_no_ground_keeps_the_plain_rail() {
        let (app, mut buf) = wrote(ThemeId::Terminal, None);
        let look = Look::new(crate::tui::ocean::frame_theme(&app));
        assert!(open(&app, &look, &mut buf).is_none());
    }
}
