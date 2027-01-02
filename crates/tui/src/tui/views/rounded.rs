use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    symbols,
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, Padding, Paragraph, Widget},
};
use unicode_width::UnicodeWidthStr;

use crate::tui::views::{ActionHint, action_footer_lines};
use codewhale_palette as palette;

pub(crate) fn typing_hints(
    locale: codewhale_localization::Locale,
    enter: codewhale_localization::MessageId,
    esc: codewhale_localization::MessageId,
) -> Vec<ActionHint> {
    [("Enter", enter), ("Esc", esc)]
        .map(|(key, id)| ActionHint::new(key, codewhale_localization::tr(locale, id)))
        .into()
}

pub(crate) const ASCII_BORDER_SET: symbols::border::Set = symbols::border::Set {
    top_left: "+",
    top_right: "+",
    bottom_left: "+",
    bottom_right: "+",
    vertical_left: "|",
    vertical_right: "|",
    horizontal_top: "-",
    horizontal_bottom: "-",
};

pub(crate) fn resolved_surface_bg(theme: &palette::UiTheme) -> Color {
    if theme.composer_bg != Color::Reset {
        theme.composer_bg
    } else {
        palette::COMPOSER_BG
    }
}

pub(crate) fn rounded_block_with_colors(
    border_color: Color,
    text_color: Color,
    bg: Color,
) -> Block<'static> {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(border_color).bg(bg))
        .style(Style::default().fg(text_color).bg(bg));
    if crate::tui::color_compat::ascii_safe_enabled() {
        block.border_set(ASCII_BORDER_SET)
    } else {
        block.border_type(BorderType::Rounded)
    }
}

pub(crate) fn rounded_titled_block(
    title: &str,
    right_meta: Option<&str>,
    active: bool,
    bg: Color,
    max_width: u16,
) -> Block<'static> {
    let border_color = if active {
        palette::WHALE_ACTION
    } else {
        palette::BORDER_COLOR
    };
    rounded_titled_block_with_colors(
        title,
        right_meta,
        border_color,
        palette::WHALE_ACTION,
        palette::TEXT_PRIMARY,
        palette::TEXT_MUTED,
        bg,
        max_width,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn rounded_titled_block_with_colors(
    title: &str,
    right_meta: Option<&str>,
    border_color: Color,
    title_color: Color,
    text_color: Color,
    meta_color: Color,
    bg: Color,
    max_width: u16,
) -> Block<'static> {
    let ascii = crate::tui::color_compat::ascii_safe_enabled();
    let rule = if ascii { "-" } else { "─" };
    let border_style = Style::default().fg(border_color).bg(bg);
    let title_style = Style::default()
        .fg(title_color)
        .bg(bg)
        .add_modifier(Modifier::BOLD);
    let meta_style = Style::default().fg(meta_color).bg(bg);
    let clipped_title =
        codewhale_tui_kit::ui_text::semantic_truncate(title, rounded_title_width(max_width));
    let mut block =
        rounded_block_with_colors(border_color, text_color, bg).title_top(Line::from(vec![
            Span::styled(rule, border_style),
            Span::styled(format!(" {clipped_title} "), title_style),
        ]));
    if let Some(meta) = right_meta
        && !meta.is_empty()
        && clipped_title.width() + meta.width() + 9 <= usize::from(max_width)
    {
        block = block.title_top(
            Line::from(vec![
                Span::styled(format!(" {meta} "), meta_style),
                Span::styled(rule, border_style),
            ])
            .right_aligned(),
        );
    }
    block
}

fn room_border(quiet: Color, accent: Color, ground: Color, active: bool) -> Color {
    if active
        && (crate::tui::color_compat::ascii_safe_enabled()
            || !matches!(
                (quiet, accent, ground),
                (Color::Rgb(..), Color::Rgb(..), Color::Rgb(..))
            ))
    {
        accent
    } else {
        quiet
    }
}

pub(super) fn light_title_edge(
    area: Rect,
    buf: &mut Buffer,
    title_end: usize,
    border: Color,
    accent: Color,
    ground: Color,
) {
    if area.width < 12
        || area.height < 3
        || !matches!(
            (border, accent, ground),
            (Color::Rgb(..), Color::Rgb(..), Color::Rgb(..))
        )
        || !buf
            .cell((area.x, area.y))
            .is_some_and(|cell| cell.symbol() == "╭")
    {
        return;
    }
    let shades = [0.92, 0.77, 0.57, 0.37, 0.20, 0.08].map(|strength| {
        codewhale_ratatui::color::contrast_safe_oklab_mix(border, accent, ground, strength, 3.0)
    });
    let x = area.left();
    let y = area.top();
    for (dy, weight) in [(0, 1), (1, 3), (2, 5)] {
        let Some(cell) = buf.cell_mut((x, y.saturating_add(dy))) else {
            continue;
        };
        if matches!(cell.symbol(), "╭" | "│") && cell.fg == border {
            cell.set_fg(shades[weight]);
        }
    }
    let first = x.saturating_add(u16::try_from(title_end).unwrap_or(u16::MAX));
    let reach = area.width.div_ceil(5).clamp(12, 24);
    let last = first
        .saturating_add(reach)
        .min(area.right().saturating_sub(1));
    for column in first..last {
        let Some(cell) = buf.cell_mut((column, y)) else {
            continue;
        };
        if cell.symbol() != "─" || cell.fg != border || !cell.modifier.is_empty() {
            break;
        }
        let band = usize::from(column - first) * shades.len() / usize::from(reach);
        cell.set_fg(shades[band]);
    }
}

fn rounded_surface_bounds(area: Rect) -> Rect {
    let margin_x = u16::from(area.width >= 96);
    let margin_y = u16::from(area.height >= 28);
    super::room_bounds(area, margin_x, margin_y)
}

pub(crate) fn rounded_surface_title_width(area: Rect) -> usize {
    rounded_title_width(rounded_surface_bounds(area).width)
}

fn rounded_title_width(max_width: u16) -> usize {
    usize::from(max_width.saturating_sub(6))
}

pub(crate) fn render_rounded_surface(
    area: Rect,
    buf: &mut Buffer,
    title: impl Into<String>,
    right_meta: Option<String>,
    active: bool,
) -> Rect {
    let theme = super::active_modal_theme();
    render_rounded_surface_themed(area, buf, title, right_meta, active, theme.as_ref())
}

pub(crate) fn render_rounded_surface_themed(
    area: Rect,
    buf: &mut Buffer,
    title: impl Into<String>,
    right_meta: Option<String>,
    active: bool,
    theme: Option<&palette::UiTheme>,
) -> Rect {
    let backdrop_bg = theme
        .map(|t| t.surface_bg)
        .filter(|c| *c != Color::Reset)
        .unwrap_or(palette::WHALE_BG);
    let bg = theme
        .map(resolved_surface_bg)
        .unwrap_or(palette::COMPOSER_BG);
    let text_fg = theme
        .map(|t| t.text_body)
        .filter(|c| *c != Color::Reset)
        .unwrap_or(palette::TEXT_PRIMARY);
    let accent = theme
        .map(|t| t.accent_primary)
        .filter(|c| *c != Color::Reset)
        .unwrap_or(palette::WHALE_ACTION);
    let quiet_border = theme
        .map(|t| t.border)
        .filter(|c| *c != Color::Reset)
        .unwrap_or(palette::BORDER_COLOR);
    let muted = theme
        .map(|t| t.text_muted)
        .filter(|c| *c != Color::Reset)
        .unwrap_or(palette::TEXT_MUTED);
    let border_color = room_border(quiet_border, accent, bg, active);

    let surface = rounded_surface_bounds(area);
    super::prepare_room(area, surface, buf, text_fg, backdrop_bg);

    let title = title.into();
    let pad_x = u16::from(surface.width >= 24);
    let block = rounded_titled_block_with_colors(
        &title,
        right_meta.as_deref(),
        border_color,
        accent,
        text_fg,
        muted,
        bg,
        surface.width,
    )
    .padding(Padding::new(pad_x, pad_x, 0, 0));
    let inner = block.inner(surface);
    block.render(surface, buf);
    super::paint_settings_surface(inner, buf, bg);
    let light = if active { accent } else { muted };
    light_title_edge(surface, buf, 4 + title.width(), border_color, light, bg);
    inner
}

pub(super) fn paint_room_shadow(area: Rect, popup_area: Rect, buf: &mut Buffer) {
    if let Some(caps) = super::ACTIVE_MODAL_THEME.with(std::cell::Cell::get).caps {
        if let Some(theme) = super::active_modal_theme()
            && theme.mode != palette::PaletteMode::Dark
        {
            let shadow = Rect::new(
                popup_area.x,
                popup_area.y,
                popup_area.width.saturating_add(2),
                popup_area.height.saturating_add(1),
            );
            for position in shadow.intersection(area).intersection(buf.area).positions() {
                let cell = &mut buf[position];
                if cell.bg == palette::WHALE_BG {
                    cell.bg = theme.surface_bg;
                }
            }
        }
        codewhale_ratatui::color::paint_translucent_shadow(
            popup_area, area, buf, caps.depth, caps.ascii,
        );
    }
}

pub(crate) fn render_rounded_modal(
    area: Rect,
    popup_area: Rect,
    buf: &mut Buffer,
    title: impl Into<String>,
    right_meta: Option<String>,
    active: bool,
) -> Rect {
    paint_room_shadow(area, popup_area, buf);

    Clear.render(popup_area, buf);
    let title = title.into();
    let pad_x = u16::from(popup_area.width >= 20);
    let theme = super::active_modal_theme().unwrap_or(palette::UI_THEME);
    let bg = resolved_surface_bg(&theme);
    let border = room_border(theme.border, theme.accent_primary, bg, active);
    let block = rounded_titled_block_with_colors(
        &title,
        right_meta.as_deref(),
        border,
        theme.accent_primary,
        theme.text_body,
        theme.text_muted,
        bg,
        popup_area.width,
    )
    .padding(Padding::new(pad_x, pad_x, 0, 0));
    let inner = block.inner(popup_area);
    block.render(popup_area, buf);
    super::paint_settings_surface(inner, buf, bg);
    let light = if active {
        theme.accent_primary
    } else {
        theme.text_muted
    };
    light_title_edge(popup_area, buf, 4 + title.width(), border, light, bg);
    inner
}

pub(crate) fn render_hairline(area: Rect, buf: &mut Buffer, border_color: Color, bg: Color) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let ch = if crate::tui::color_compat::ascii_safe_enabled() {
        "-"
    } else {
        "─"
    };
    Paragraph::new(Line::from(Span::styled(
        ch.repeat(usize::from(area.width)),
        Style::default().fg(border_color).bg(bg),
    )))
    .render(Rect::new(area.x, area.y, area.width, 1), buf);
}

pub(crate) fn render_rounded_footer(inner: Rect, buf: &mut Buffer, hints: &[ActionHint]) -> Rect {
    let theme = super::active_modal_theme().unwrap_or(palette::UI_THEME);
    render_rounded_footer_themed(inner, buf, hints, theme.composer_bg, theme.border)
}

pub(crate) fn render_rounded_footer_themed(
    inner: Rect,
    buf: &mut Buffer,
    hints: &[ActionHint],
    bg: Color,
    border_color: Color,
) -> Rect {
    let lines = action_footer_lines(hints, inner.width);
    if lines.is_empty() || inner.height == 0 {
        return inner;
    }
    let footer_height = u16::try_from(lines.len())
        .unwrap_or(u16::MAX)
        .min(inner.height);
    let show_divider = inner.height >= footer_height.saturating_add(5);
    let divider_height = u16::from(show_divider);
    let footer_area = Rect {
        x: inner.x,
        y: inner.y + inner.height - footer_height,
        width: inner.width,
        height: footer_height,
    };
    Paragraph::new(lines)
        .style(Style::default().bg(bg))
        .render(footer_area, buf);
    if show_divider {
        render_hairline(
            Rect::new(inner.x, footer_area.y.saturating_sub(1), inner.width, 1),
            buf,
            border_color,
            bg,
        );
    }
    Rect {
        x: inner.x,
        y: inner.y,
        width: inner.width,
        height: inner
            .height
            .saturating_sub(footer_height.saturating_add(divider_height)),
    }
}

pub(crate) fn pad_selected_line(
    mut line: Line<'static>,
    width: usize,
    style: Style,
) -> Line<'static> {
    let used: usize = line.spans.iter().map(|s| s.content.width()).sum();
    if used < width {
        line.spans
            .push(Span::styled(" ".repeat(width - used), style));
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_modal_casts_translucent_shadow_and_sculpted_specular_rim() {
        let area = Rect::new(0, 0, 60, 18);
        let popup = Rect::new(10, 4, 36, 9);
        let mut buf = Buffer::empty(area);
        let ocean = Color::Rgb(0x10, 0x2a, 0x45);
        buf.set_style(area, Style::default().bg(ocean));

        let caps = codewhale_ratatui::Caps {
            depth: codewhale_ratatui::color::ColorDepth::TrueColor,
            ascii: false,
            appearance: codewhale_ratatui::detect::Appearance::Dark,
        };
        let _scope =
            super::super::ModalThemeScope::with_ocean(Some(palette::UI_THEME), None, Some(caps));
        let inner = render_rounded_modal(area, popup, &mut buf, "Preview", None, true);
        assert!(inner.width > 0 && inner.height > 0);
        assert_ne!(
            buf[(popup.x + popup.width / 2, popup.y)].fg,
            buf[(popup.x + popup.width / 2, popup.bottom() - 1)].fg
        );
        assert_eq!(buf[(popup.right(), popup.y)].symbol(), "▄");
        assert_eq!(buf[(popup.x + 2, popup.bottom())].symbol(), "▀");
        assert_ne!(buf[(popup.right(), popup.y + 2)].bg, ocean);
        assert_ne!(
            buf[(popup.right(), popup.y + 2)].bg,
            palette::SURFACE_ELEVATED
        );
    }

    #[test]
    fn a_light_theme_never_casts_a_black_shadow() {
        let area = Rect::new(0, 0, 60, 18);
        let popup = Rect::new(10, 4, 36, 9);
        let caps = codewhale_ratatui::Caps {
            depth: codewhale_ratatui::color::ColorDepth::TrueColor,
            ascii: false,
            appearance: codewhale_ratatui::detect::Appearance::Light,
        };
        let paper = Color::Rgb(0xf4, 0xf6, 0xfa);
        for surface_bg in [Color::Reset, paper] {
            let mut theme = palette::LIGHT_UI_THEME;
            theme.surface_bg = surface_bg;
            let mut buf = Buffer::empty(area);
            buf.set_style(area, Style::default().bg(palette::WHALE_BG));
            let _scope = super::super::ModalThemeScope::with_ocean(Some(theme), None, Some(caps));
            render_rounded_modal(area, popup, &mut buf, "Preview", None, true);
            let below = &buf[(popup.x + 2, popup.bottom())];
            if surface_bg == Color::Reset {
                assert_eq!((below.symbol(), below.bg), (" ", Color::Reset));
            } else {
                let Color::Rgb(red, _, _) = below.fg else {
                    panic!("no shadow: {below:?}")
                };
                assert_eq!((below.symbol(), below.bg), ("▀", paper));
                assert!(red > 0x80, "{below:?}");
            }
        }
    }

    #[test]
    fn rooms_keep_the_launch_water_at_screen_coordinates_and_opaque_controls() {
        let area = Rect::new(3, 2, 106, 39);
        let theme = palette::UNDERWATER_UI_THEME;
        let caps = crate::tui::color_compat::ColorCompatBackend::new(
            std::io::sink(),
            palette::ColorDepth::TrueColor,
            palette::PaletteMode::Dark,
        )
        .native_ocean_caps();
        let ocean = crate::tui::ocean::OceanColumn::still_room(area, &theme, Some(caps)).unwrap();
        let scope = super::super::ModalThemeScope::with_ocean(Some(theme), Some(ocean), Some(caps));
        let mut home = Buffer::empty(area);
        home.set_style(area, Style::default().bg(theme.surface_bg));
        ocean.paint_matching_native(area, &mut home, theme.surface_bg, &theme, &[]);
        let mut room = Buffer::empty(area);
        room[(area.x + 8, area.y)]
            .set_symbol("x")
            .set_style(Style::default().add_modifier(Modifier::REVERSED));
        let body = render_rounded_surface(area, &mut room, "Settings", None, true);
        assert_eq!(room[(area.x + 8, area.y)].symbol(), " ");
        assert!(room[(area.x + 8, area.y)].modifier.is_empty());
        let sample = |offset| room[(area.x + offset, area.y)].bg;
        assert_ne!(sample(4), sample(85));
        for x in area.left()..area.right() {
            assert_eq!(room[(x, area.y)].bg, home[(x, area.y)].bg);
        }
        assert_eq!(room[(body.x, body.y)].bg, resolved_surface_bg(&theme));
        assert!(body.x >= area.x + 4 && body.y >= area.y + 2);
        let narrow = Rect::new(0, 0, 80, 24);
        assert_eq!(
            super::super::room_bounds(narrow, 1, 1),
            Rect::new(1, 1, 78, 22)
        );
        drop(scope);
        let custom = theme.with_background_color(Color::Rgb(30, 16, 25));
        let custom_water =
            crate::tui::ocean::OceanColumn::still_room(area, &custom, Some(caps)).unwrap();
        let _custom =
            super::super::ModalThemeScope::with_ocean(Some(custom), Some(custom_water), Some(caps));
        let custom_body = render_rounded_surface(area, &mut room, "Settings", None, true);
        assert_eq!(
            room[(area.x + 4, area.y)].bg,
            room[(area.x + 85, area.y)].bg
        );
        assert_ne!(
            room[(area.x + 85, area.y)].bg,
            home[(area.x + 85, area.y)].bg
        );
        assert_eq!(
            room[(custom_body.x, custom_body.y)].bg,
            resolved_surface_bg(&custom)
        );
        let light = palette::LIGHT_UI_THEME;
        assert!(crate::tui::ocean::OceanColumn::still_room(area, &light, Some(caps)).is_none());
    }

    #[test]
    fn settings_carry_still_chat_light_inside_the_surface() {
        use super::super::{ModalKind, ModalThemeScope};
        let area = Rect::new(0, 0, 106, 39);
        let theme = palette::UNDERWATER_UI_THEME;
        let caps = crate::tui::color_compat::ColorCompatBackend::new(
            std::io::sink(),
            palette::ColorDepth::TrueColor,
            palette::PaletteMode::Dark,
        )
        .native_ocean_caps();
        let _theme = ModalThemeScope::with_ocean(Some(theme), None, Some(caps));
        let draw = |kind| {
            let _surface = ModalThemeScope::for_view(kind, area);
            let mut buf = Buffer::empty(area);
            let body = render_rounded_surface(area, &mut buf, "Settings", None, true);
            (body, buf)
        };
        let (body, settings) = draw(ModalKind::Config);
        let (_, models) = draw(ModalKind::ModelPicker);
        let (_, approval) = draw(ModalKind::Approval);
        let left = (body.x + 2, body.y + 2);
        let right = (body.right() - 3, body.y + 2);
        assert_ne!(settings[left].bg, settings[right].bg);
        assert_eq!(settings[left], models[left]);
        assert_eq!(approval[left].bg, resolved_surface_bg(&theme));
        assert_eq!(settings[left].symbol(), " ");
        let _preview = ModalThemeScope::enter(Some(palette::LIGHT_UI_THEME));
        let (body, preview) = draw(ModalKind::ThemePicker);
        assert_eq!(
            preview[(body.x, body.y)].bg,
            resolved_surface_bg(&palette::LIGHT_UI_THEME)
        );
    }

    #[test]
    fn room_light_follows_the_title_and_leaves_actions_and_reading_surface_alone() {
        let area = Rect::new(3, 2, 76, 16);
        for theme in [
            palette::UI_THEME,
            palette::LIGHT_UI_THEME,
            palette::TERMINAL_UI_THEME,
        ] {
            let mut buf = Buffer::empty(area);
            let inner = render_rounded_surface_themed(
                area,
                &mut buf,
                "Models",
                Some("Provider".to_string()),
                true,
                Some(&theme),
            );
            assert_eq!(inner, Rect::new(5, 3, 72, 14));
            let title = &buf[(area.x + 3, area.y)];
            assert_eq!(title.symbol(), "M");
            assert!(title.modifier.contains(Modifier::BOLD));
            let rim = &buf[(area.x + 10, area.y)];
            let far = &buf[(area.x + 42, area.y)];
            assert_eq!(rim.symbol(), far.symbol());
            if matches!(theme.border, Color::Rgb(..)) {
                assert_ne!(rim.fg, far.fg);
                assert_eq!(far.fg, theme.border);
            } else {
                assert_eq!(rim.fg, far.fg);
            }
            assert_eq!(buf[(inner.x, inner.y)].symbol(), " ");
            assert_eq!(buf[(inner.x, inner.y)].bg, resolved_surface_bg(&theme));
            let meta = if theme.text_muted == Color::Reset {
                palette::TEXT_MUTED
            } else {
                theme.text_muted
            };
            assert_eq!(buf[(area.right() - 6, area.y)].fg, meta);
        }
    }

    #[test]
    fn rounded_modal_shadow_noops_on_reset_ground() {
        let area = Rect::new(0, 0, 60, 18);
        let popup = Rect::new(10, 4, 36, 9);
        let mut buf = Buffer::empty(area);
        let caps = codewhale_ratatui::Caps {
            depth: codewhale_ratatui::color::ColorDepth::TrueColor,
            ascii: false,
            appearance: codewhale_ratatui::detect::Appearance::Dark,
        };
        let _scope =
            super::super::ModalThemeScope::with_ocean(Some(palette::UI_THEME), None, Some(caps));
        render_rounded_modal(area, popup, &mut buf, "Preview", None, false);
        assert_eq!(buf[(popup.right(), popup.y + 2)].bg, Color::Reset);
        assert_eq!(buf[(popup.x + 2, popup.bottom())].symbol(), " ");
    }
}
