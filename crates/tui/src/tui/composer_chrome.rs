//! Compatibility policy facade over the adopted kit composer plan.
use crate::tui::app::ComposerDensity;
use codewhale_ratatui::{NativeComposerDensity, native_composer_height};
fn density(value: ComposerDensity) -> NativeComposerDensity {
    match value {
        ComposerDensity::Compact => NativeComposerDensity::Compact,
        ComposerDensity::Comfortable => NativeComposerDensity::Comfortable,
        ComposerDensity::Spacious => NativeComposerDensity::Spacious,
    }
}
pub fn desired_height(
    rows: usize,
    menus: usize,
    available: u16,
    value: ComposerDensity,
    panel: bool,
) -> u16 {
    native_composer_height(rows, menus, available, density(value), panel)
}

pub(super) fn waterline_phase(app: &crate::tui::app::App) -> Option<std::time::Duration> {
    (!app.launch.visible
        && crate::tui::underwater::ambient_life_motion_enabled(app)
        && crate::tui::underwater::ambient_motion_terminal_supported(app)
        && app.viewport.ocean_caps.is_some_and(|caps| !caps.ascii)
        && app
            .viewport
            .last_composer_area
            .is_some_and(|area| area.width >= 4 && area.height >= 2))
    .then(|| {
        std::time::Duration::from_millis(
            u64::try_from(app.ambient_clock_ms / 2).unwrap_or_default(),
        )
    })
}

pub(super) fn paint_waterline(
    area: ratatui::layout::Rect,
    buf: &mut ratatui::buffer::Buffer,
    theme: &codewhale_palette::UiTheme,
    elapsed: std::time::Duration,
) {
    let area = area.intersection(buf.area);
    if area.width < 4 || area.height < 2 {
        return;
    }
    use codewhale_ratatui::{
        color::{blend, mix_oklab},
        ocean::ocean_volumetric_caustic,
    };
    let body = theme.composer_bg;
    let crest = mix_oklab(body, theme.accent_secondary, 0.71);
    let trough = mix_oklab(body, theme.accent_primary, 0.32);
    let surface = mix_oklab(body, theme.accent_secondary, 0.18);
    for x in area.left()..area.right() {
        let cell = &mut buf[(x, area.top())];
        if cell.fg == theme.border && matches!(cell.symbol(), "─" | "╭" | "╮") {
            let light = ocean_volumetric_caustic(elapsed, x - area.left(), 0, area.width, 1);
            cell.set_fg(blend(crest, trough, light))
                .set_bg(blend(surface, body, light));
        }
    }
}

#[cfg(test)]
pub use codewhale_ratatui::native_composer_top_padding as top_padding;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waterline_only_lights_the_native_neutral_outline() {
        use codewhale_palette::UNDERWATER_UI_THEME as theme;
        use ratatui::{buffer::Buffer, layout::Rect};
        let area = Rect::new(3, 4, 106, 4);
        let mut buf = Buffer::empty(area);
        for x in area.left()..area.right() {
            buf[(x, area.y)]
                .set_symbol("─")
                .set_fg(theme.border)
                .set_bg(theme.composer_bg);
        }
        buf[(7, 4)].set_fg(theme.warning);
        buf[(8, 4)].set_symbol("S");
        buf[(9, 5)].set_symbol("─").set_fg(theme.border);
        let before = buf.clone();
        paint_waterline(area, &mut buf, &theme, std::time::Duration::ZERO);
        let mut drifting = before.clone();
        paint_waterline(
            area,
            &mut drifting,
            &theme,
            std::time::Duration::from_millis(750),
        );
        assert_ne!(drifting, buf);
        for x in area.left()..area.right() {
            assert_eq!(drifting[(x, 4)].symbol(), before[(x, 4)].symbol());
        }
        for pos in [(7, 4), (8, 4), (9, 5)] {
            assert_eq!(buf[pos], before[pos]);
            assert_eq!(drifting[pos], before[pos]);
        }
        assert_ne!(buf[(3, 4)].fg, before[(3, 4)].fg);
        assert_ne!(buf[(3, 4)].fg, buf[(21, 4)].fg);
    }

    #[test]
    fn short_composer_respects_density_and_keeps_padding_below_the_caret() {
        for (density, height) in [
            (ComposerDensity::Compact, 2),
            (ComposerDensity::Comfortable, 3),
            (ComposerDensity::Spacious, 4),
        ] {
            assert_eq!(desired_height(1, 0, 8, density, false), height);
        }
        assert_eq!(
            top_padding(1, 2),
            0,
            "one spare row belongs below the input"
        );
        assert_eq!(top_padding(1, 3), 1);
    }

    #[test]
    fn compact_height_sheds_border_before_content() {
        // Only two rows available: keep a border + one content row.
        let height = desired_height(1, 0, 2, ComposerDensity::Comfortable, false);
        assert_eq!(height, 2);
    }

    #[test]
    fn content_growth_expands_past_the_density_cap_up_to_available_room() {
        // Six content rows + border fits under the Comfortable cap of 9.
        let height = desired_height(6, 0, 12, ComposerDensity::Comfortable, false);
        assert_eq!(height, 7, "typed content must grow the composer: {height}");

        let comfortable = desired_height(20, 0, 30, ComposerDensity::Comfortable, false);
        assert_eq!(comfortable, 21, "Comfortable grows past its cap of 9");
        let spacious = desired_height(20, 0, 30, ComposerDensity::Spacious, false);
        assert_eq!(spacious, 21, "Spacious grows past its cap of 12");
    }

    #[test]
    fn spacious_panel_reserves_input_padding_and_both_borders() {
        let height = desired_height(1, 0, 12, ComposerDensity::Spacious, true);
        assert_eq!(height, 5, "panel = 2 borders + 3 input rows, got {height}");
    }
}
