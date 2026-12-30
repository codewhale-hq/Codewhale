use std::{
    cell::RefCell,
    io::{self, Write},
    marker::PhantomData,
    sync::{Arc, Mutex},
};

use codewhale_palette::{ColorDepth, PaletteMode};
use codewhale_ratatui::{BarFact, LogoShow, Picture, PictureShelf, Theme};
use ratatui::buffer::{Cell, CellDiffOption};

mod marks;
#[cfg(test)]
mod tests;

pub(crate) use marks::{maker_logo, provider_logo};

fn detect(depth: ColorDepth, ascii: bool, get: impl Fn(&str) -> Option<String>) -> LogoShow {
    let term = get("TERM").unwrap_or_default().to_ascii_lowercase();
    if ascii
        || matches!(depth, ColorDepth::Monochrome | ColorDepth::Ansi16)
        || get("NO_COLOR").is_some()
        || term == "dumb"
    {
        return LogoShow::Letters;
    }
    if get("TMUX").is_some()
        || get("STY").is_some()
        || term.starts_with("screen")
        || term.starts_with("tmux")
    {
        return LogoShow::Dots;
    }
    let program = get("TERM_PROGRAM").unwrap_or_default().to_ascii_lowercase();
    if matches!(program.as_str(), "ghostty" | "kitty")
        || matches!(term.as_str(), "xterm-ghostty" | "xterm-kitty")
        || get("KITTY_WINDOW_ID").is_some_and(|id| !id.is_empty())
    {
        LogoShow::Pictures
    } else {
        LogoShow::Dots
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Graphics {
    show: LogoShow,
    light: bool,
    shelf: Option<Arc<Mutex<PictureShelf>>>,
    whale: Arc<Mutex<Option<(Theme, u32)>>>,
}

thread_local! {
    static FRAME: RefCell<Option<Graphics>> = const { RefCell::new(None) };
}

pub(crate) struct FrameGuard {
    previous: Option<Graphics>,
    same_thread: PhantomData<*const ()>,
}

impl Drop for FrameGuard {
    fn drop(&mut self) {
        FRAME.set(self.previous.take());
    }
}

impl Graphics {
    pub(super) fn detect(depth: ColorDepth, ascii: bool) -> Self {
        Self::new(detect(depth, ascii, |k| {
            std::env::var_os(k).map(|s| s.to_string_lossy().into_owned())
        }))
    }

    pub(super) fn new(show: LogoShow) -> Self {
        Self {
            show,
            light: false,
            whale: Arc::default(),
            shelf: (show == LogoShow::Pictures).then(|| {
                let seed = std::process::id().wrapping_mul(0x9e37_79b1);
                Arc::new(Mutex::new(PictureShelf::new(seed)))
            }),
        }
    }

    pub(super) fn frame(&self, mode: PaletteMode) -> Self {
        let mut frame = self.clone();
        frame.light = matches!(mode, PaletteMode::Light | PaletteMode::SolarizedLight);
        if mode == PaletteMode::Grayscale {
            frame.show = LogoShow::Letters;
        }
        frame
    }

    pub(crate) fn enter(self) -> FrameGuard {
        FrameGuard {
            previous: FRAME.replace(Some(self)),
            same_thread: PhantomData,
        }
    }

    fn with_shelf<T>(&self, f: impl FnOnce(&mut PictureShelf) -> T) -> Option<T> {
        let mut shelf = self
            .shelf
            .as_ref()?
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        Some(f(&mut shelf))
    }

    pub(super) fn flush(&self, writer: &mut impl Write) -> io::Result<()> {
        if let Some(bytes) = self.with_shelf(PictureShelf::take).flatten() {
            let result = writer
                .write_all(bytes.as_bytes())
                .and_then(|()| writer.flush());
            if let Err(error) = result {
                if let Err(cleanup) = self.clear(writer) {
                    tracing::debug!(?cleanup, "could not discard interrupted picture upload");
                }
                return Err(error);
            }
        }
        Ok(())
    }

    pub(super) fn clear(&self, writer: &mut impl Write) -> io::Result<()> {
        self.whale.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(bytes) = self.with_shelf(PictureShelf::clear)
            && !bytes.is_empty()
        {
            writer.write_all(bytes.as_bytes())?;
            writer.flush()?;
        }
        Ok(())
    }
}

pub(super) fn is_placeholder(cell: &Cell) -> bool {
    matches!(cell.diff_option, CellDiffOption::ForcedWidth(width) if width.get() == 1)
        && cell.symbol().starts_with('\u{10eeee}')
}

pub(crate) fn logo_show() -> LogoShow {
    FRAME.with_borrow(|frame| frame.as_ref().map_or(LogoShow::Letters, |g| g.show))
}

pub(crate) fn whale(theme: Theme) -> Option<Picture<'static>> {
    FRAME.with_borrow(|frame| {
        let graphics = frame.as_ref().filter(|g| g.show == LogoShow::Pictures)?;
        let mut saved = graphics.whale.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((old, id)) = *saved
            && old == theme
        {
            return Some(Picture::Kitty(id));
        }
        let look = super::ocean::frame_look(theme);
        let id = graphics.with_shelf(|shelf| shelf.whale(&look.coat, 2, 1))??;
        *saved = Some((theme, id));
        Some(Picture::Kitty(id))
    })
}

pub(crate) fn decorate_bar(
    facts: &mut [BarFact<'_>],
    theme: &Theme,
    open: Option<usize>,
) -> LogoShow {
    FRAME.with_borrow(|frame| {
        let Some(graphics) = frame else {
            return LogoShow::Letters;
        };
        if graphics.show == LogoShow::Pictures {
            graphics.with_shelf(|shelf| {
                for (index, fact) in facts.iter_mut().enumerate() {
                    let Some(icon) = fact.icon.as_mut() else {
                        continue;
                    };
                    let inactive =
                        open != Some(index) && fact.parts.iter().all(|(v, _)| v.is_empty());
                    if inactive && fact.rare {
                        continue;
                    }
                    if let Some(id) = shelf.dock_icon(
                        icon.kind(),
                        theme,
                        icon.chosen_hue(),
                        icon.is_quiet() || inactive,
                        icon.fill_level(),
                        2,
                        1,
                    ) {
                        *icon = icon.clone().picture(Picture::Kitty(id));
                    }
                }
            });
        }
        graphics.show
    })
}
