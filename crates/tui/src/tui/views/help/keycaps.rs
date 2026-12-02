use std::time::Duration;

use codewhale_palette::UiTheme;
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
};
use tachyonfx::{EffectRenderer, Interpolation, fx};
use unicode_width::UnicodeWidthStr;

pub(super) const PULSE: Duration = Duration::from_millis(240);

pub(super) fn is_shortcut(chord: &str) -> bool {
    !chord.is_empty() && !chord.starts_with(['/', '@'])
}

fn key_face(key: &str, ascii: bool) -> String {
    let key = if ascii {
        match key {
            "⌥" => "Alt",
            "↑" => "Up",
            "↓" => "Down",
            "←" => "Left",
            "→" => "Right",
            _ => key,
        }
    } else {
        key
    };
    format!("[{key}]")
}

fn alternatives(label: &str, ascii: bool) -> Vec<String> {
    let mut alternatives = Vec::new();
    for chord in label.split(" / ").filter(|chord| is_shortcut(chord)) {
        let chord = chord.split(" (").next().unwrap_or(chord).replace('⌥', "⌥+");
        let sequence = chord.split_whitespace().collect::<Vec<_>>();
        let Some((&last, prior)) = sequence.split_last() else {
            continue;
        };
        let mut prefix = String::new();
        for press in prior {
            prefix.push_str(&key_face(press, ascii));
            prefix.push_str(if ascii { " > " } else { " → " });
        }
        let (modifiers, key) = last.rsplit_once('+').unwrap_or(("", last));
        for modifier in modifiers.split('+').filter(|part| !part.is_empty()) {
            prefix.push_str(&key_face(modifier, ascii));
            prefix.push('+');
        }
        if key == "/" {
            alternatives.push(format!("{prefix}{}", key_face(key, ascii)));
        } else {
            for key in key.split('/') {
                let face = match key.split_once('-') {
                    Some((low, high)) if low.len() == 1 && high.len() == 1 => {
                        let separator = if ascii { "-" } else { "–" };
                        format!(
                            "{}{separator}{}",
                            key_face(low, ascii),
                            key_face(high, ascii)
                        )
                    }
                    _ => key_face(key, ascii),
                };
                alternatives.push(format!("{prefix}{face}"));
            }
        }
    }
    alternatives
}

pub(super) fn paint(
    chord: &str,
    area: Rect,
    buf: &mut Buffer,
    theme: &UiTheme,
    elapsed: Option<Duration>,
    ascii: bool,
) {
    let area = area.intersection(buf.area);
    if area.is_empty() {
        return;
    }
    let style = Style::new()
        .bg(theme.elevated_bg)
        .fg(codewhale_palette::enforce_contrast(
            theme.text_body,
            theme.elevated_bg,
            4.5,
        ))
        .add_modifier(Modifier::BOLD);
    let mut x = area.left();
    for chord in alternatives(chord, ascii) {
        let width = chord.width();
        let gap = if x == area.left() { 0 } else { 3 };
        if width + gap > usize::from(area.right() - x) {
            continue;
        }
        if gap > 0 {
            buf.set_string(x, area.y, " / ", Style::new().fg(theme.text_muted));
            x += 3;
        }
        buf.set_string(x, area.y, &chord, style);
        if !ascii && let Some(age) = elapsed.filter(|age| *age < PULSE) {
            let ink =
                codewhale_palette::enforce_contrast(theme.accent_secondary, theme.elevated_bg, 4.5);
            let mut press = fx::fade_from_fg(ink, (PULSE, Interpolation::QuadOut));
            buf.render_effect(&mut press, Rect::new(x, area.y, width as u16, 1), age);
        }
        x += width as u16;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chord_faces_preserve_alternatives_modifiers_and_sequences() {
        assert_eq!(
            alternatives("⌥Shift+G / Ctrl+←/→ / Esc Esc / Ctrl+/ / /help", true),
            [
                "[Alt]+[Shift]+[G]",
                "[Ctrl]+[Left]",
                "[Ctrl]+[Right]",
                "[Esc] > [Esc]",
                "[Ctrl]+[/]"
            ]
        );
        assert_eq!(alternatives("⌥1-8 / @path", false), ["[⌥]+[1]–[8]"]);
    }

    #[test]
    fn press_changes_only_ink_and_finishes_at_the_static_frame() {
        let area = Rect::new(2, 1, 17, 1);
        let render = |age, ascii| {
            let mut buf = Buffer::empty(Rect::new(0, 0, 32, 3));
            paint(
                "Ctrl+Home / Ctrl+End",
                area,
                &mut buf,
                &codewhale_palette::UI_THEME,
                age,
                ascii,
            );
            buf
        };
        let rest = render(None, false);
        let first = render(Some(Duration::ZERO), false);
        let mid = render(Some(PULSE / 2), false);
        assert_ne!(first[(2, 1)].fg, rest[(2, 1)].fg);
        assert_ne!(first[(2, 1)].fg, mid[(2, 1)].fg);
        for x in 0..32 {
            assert_eq!(first[(x, 1)].symbol(), rest[(x, 1)].symbol());
        }
        assert_eq!(first[(14, 1)].symbol(), "]");
        assert_eq!(first[(15, 1)].symbol(), " ");
        assert_eq!(render(Some(PULSE), false), rest);
        assert_eq!(render(Some(Duration::ZERO), true), render(None, true));
    }
}
