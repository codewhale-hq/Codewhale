//! Everything one theme needs prepared, in one place to hold.
//!
//! A frame is made in the same order every time:
//!
//! ```no_run
//! use codewhale_ratatui::{
//!     Bar, BarState, LightField, Look, MessageBox, Paint, Pier, PierState, PierView,
//! };
//! # fn draw(frame: &mut ratatui::Frame, look: &Look, bar: &BarState, pier: &PierState) {
//! let area = frame.area();
//! let buf = frame.buffer_mut();
//! look.begin(area, buf);                                  // 1. a flat page
//! let bar = Bar::new(&[], &[]).state(bar);
//! let layout = bar.layout(area);                          // 2. the bar takes its edge
//! bar.paint(area, buf, &look.theme);
//! let view = PierView::new(layout.room(), 5);             // 3. everything else goes
//! MessageBox::new("").paint(view.foot, buf, &look.theme); //    where the view says
//! let light = LightField::new(area, layout.surface());    // 4. the water, last, and
//! Pier::new(look, pier, view).finish(light, buf);         //    what lives in it
//! # }
//! ```
//!
//! A page with no pier ends with [`Look::finish`] instead: the same water, with
//! nothing in it.
//!
//! Make a [`Look`] when the theme changes, not every frame: it dyes the
//! whale's coat and fits the light to the theme's words.

use ratatui::{buffer::Buffer, layout::Rect};

use crate::{Coat, LightField, Role, Sea, Theme};

/// A theme, with its water and its whale ready.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub theme: Theme,
    pub coat: Coat,
    /// `None` where water would not be right: see [`Sea::for_theme`].
    pub sea: Option<Sea>,
}

impl Look {
    #[must_use]
    pub fn new(theme: Theme) -> Self {
        Self {
            coat: Coat::new(&theme),
            sea: Sea::for_theme(&theme),
            theme,
        }
    }

    /// Lay the flat page every other part is drawn on.
    pub fn begin(&self, area: Rect, buf: &mut Buffer) {
        let page = self
            .theme
            .fg(Role::Foreground)
            .patch(self.theme.bg(Role::Background));
        buf.set_style(area, page);
    }

    /// Pour the sea over a finished frame. Without one this does nothing, and
    /// the flat planes and lit edges stand on their own.
    pub fn finish(&self, light: &LightField, buf: &mut Buffer) {
        if let Some(sea) = &self.sea {
            sea.pour(light, buf);
        }
    }
}
