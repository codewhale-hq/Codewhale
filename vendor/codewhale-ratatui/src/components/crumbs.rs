//! Where you are, and the way back.

use std::borrow::Cow;

use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::Modifier,
};

use crate::{Paint, Role, Theme, glyphs, text};

/// `Models › DeepSeek › deepseek-v4-pro`: every step but the last can be
/// clicked, and the last is where you are.
///
/// When it does not fit, the oldest steps go first and an ellipsis stands for
/// them. Where you are is never dropped.
#[derive(Clone, Debug)]
pub struct Crumbs<'a> {
    steps: &'a [Cow<'a, str>],
    hovered: Option<usize>,
}

impl<'a> Crumbs<'a> {
    /// From the outermost step to where you are.
    #[must_use]
    pub const fn new(steps: &'a [Cow<'a, str>]) -> Self {
        Self {
            steps,
            hovered: None,
        }
    }

    #[must_use]
    pub const fn hovered(mut self, step: Option<usize>) -> Self {
        self.hovered = step;
        self
    }

    /// Each step that shows, by index, and its cells.
    fn plan(&self, area: Rect, ascii: bool) -> (Vec<(usize, Rect)>, bool) {
        let width = |i: usize| text::width(&text::display_safe(&self.steps[i]));
        let ellipsis = text::width(glyphs::pick(glyphs::ELLIPSIS, ascii)) + 3;
        let room = usize::from(area.width);
        let mut first = 0;
        while first + 1 < self.steps.len() {
            let words: usize = (first..self.steps.len()).map(width).sum();
            let joins = 3 * (self.steps.len() - 1 - first);
            let lead = if first > 0 { ellipsis } else { 0 };
            if words + joins + lead <= room {
                break;
            }
            first += 1;
        }
        let mut x = area.x;
        if first > 0 {
            x = x.saturating_add(ellipsis as u16);
        }
        let mut out = Vec::new();
        for i in first..self.steps.len() {
            let room = area.right().saturating_sub(x);
            let w = (width(i) as u16).min(room);
            if w == 0 {
                break;
            }
            out.push((i, Rect::new(x, area.y, w, 1)));
            x = x.saturating_add(w + 3);
        }
        (out, first > 0)
    }

    /// The steps a pointer can press. Where you are is not one of them.
    #[must_use]
    pub fn hitboxes(&self, area: Rect, theme: &Theme) -> Vec<(usize, Rect)> {
        let (mut plan, _) = self.plan(area, theme.ascii());
        plan.retain(|(i, _)| i + 1 < self.steps.len());
        plan
    }

    #[must_use]
    pub fn step_at(&self, area: Rect, at: Position, theme: &Theme) -> Option<usize> {
        self.hitboxes(area, theme)
            .into_iter()
            .find(|(_, step)| step.contains(at))
            .map(|(i, _)| i)
    }
}

impl Paint for Crumbs<'_> {
    fn paint(&self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        let area = area.intersection(buf.area);
        if area.is_empty() || self.steps.is_empty() {
            return;
        }
        let ascii = theme.ascii();
        let join = glyphs::pick("›", ascii);
        let (plan, cut) = self.plan(area, ascii);
        if cut && area.width > 3 {
            buf.set_stringn(
                area.x,
                area.y,
                format!("{} {join}", glyphs::pick(glyphs::ELLIPSIS, ascii)),
                usize::from(area.width),
                theme.fg(Role::Hint),
            );
        }
        for (i, step) in plan {
            let here = i + 1 == self.steps.len();
            let word = text::display_safe(&self.steps[i]);
            let ink = if here {
                theme.fg(Role::Foreground).add_modifier(Modifier::BOLD)
            } else {
                theme.fg(Role::Muted)
            };
            buf.set_string(
                step.x,
                step.y,
                text::truncate(&word, usize::from(step.width), ascii),
                ink,
            );
            if !here {
                if self.hovered == Some(i) {
                    super::paint_link(step, buf, theme);
                }
                let x = step.right() + 1;
                if x < area.right() {
                    buf.set_string(x, step.y, join, theme.fg(Role::Hint));
                }
            }
        }
    }
}
