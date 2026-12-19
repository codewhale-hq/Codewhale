//! Brightness scaling for theme RGB colors.
//!
//! Split out of `ocean` so animation helpers such as `hot_tail` and
//! `hover_hit` can brighten theme colors without depending on the full
//! underwater renderer.

use ratatui::style::Color;

/// Scale the RGB channels of `value` by `brightness`, clamped to `0..=255`.
///
/// Non-RGB colors (including named and indexed colors) are returned unchanged.
#[must_use]
pub fn scale_color(value: Color, brightness: f32) -> Color {
    let Color::Rgb(r, g, b) = value else {
        return value;
    };
    Color::Rgb(
        (f32::from(r) * brightness).round().clamp(0.0, 255.0) as u8,
        (f32::from(g) * brightness).round().clamp(0.0, 255.0) as u8,
        (f32::from(b) * brightness).round().clamp(0.0, 255.0) as u8,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_rgb_channels() {
        assert_eq!(
            scale_color(Color::Rgb(100, 50, 200), 0.5),
            Color::Rgb(50, 25, 100)
        );
    }

    #[test]
    fn clamps_and_passes_non_rgb_through() {
        assert_eq!(
            scale_color(Color::Rgb(250, 10, 128), 2.0),
            Color::Rgb(255, 20, 255)
        );
        assert_eq!(scale_color(Color::Red, 0.5), Color::Red);
    }
}
