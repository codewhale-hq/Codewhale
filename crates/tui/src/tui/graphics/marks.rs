use std::sync::OnceLock;

use codewhale_ratatui::{Logo, LogoArt, LogoShow, Picture};

use super::FRAME;

mod catalog;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    HuggingFace,
    OpenRouterGrape,
    OpenRouterVolt,
}

fn provider(id: &str, light: bool) -> Option<Mark> {
    match id {
        "huggingface" => Some(Mark::HuggingFace),
        "openrouter" if light => Some(Mark::OpenRouterGrape),
        "openrouter" => Some(Mark::OpenRouterVolt),
        _ => None,
    }
}

fn valid_size(cols: u16, rows: u16) -> bool {
    matches!((cols, rows), (2, 1) | (6, 3) | (8, 4) | (12, 6))
}

impl Mark {
    fn key(self) -> &'static str {
        match self {
            Self::HuggingFace => "huggingface",
            Self::OpenRouterGrape => "openrouter-grape",
            Self::OpenRouterVolt => "openrouter-volt",
        }
    }

    fn png(self) -> &'static [u8] {
        match self {
            Self::HuggingFace => include_bytes!("../../../assets/marks/huggingface.png"),
            Self::OpenRouterGrape => include_bytes!("../../../assets/marks/openrouter-grape.png"),
            Self::OpenRouterVolt => include_bytes!("../../../assets/marks/openrouter-volt.png"),
        }
    }

    fn dots(self) -> Option<&'static LogoArt> {
        static ART: OnceLock<Option<LogoArt>> = OnceLock::new();
        if self != Self::HuggingFace {
            return None;
        }
        ART.get_or_init(|| {
            let pixels = image::load_from_memory_with_format(self.png(), image::ImageFormat::Png)
                .ok()?
                .into_rgba8();
            LogoArt::new(
                pixels.width().try_into().ok()?,
                pixels.height().try_into().ok()?,
                pixels.into_raw(),
            )
        })
        .as_ref()
    }
}

pub(crate) fn maker_logo(id: &str, name: &str, cols: u16, rows: u16) -> Logo<'static> {
    brand_logo(id, name, cols, rows, false)
}

pub(crate) fn provider_logo(id: &str, name: &str, cols: u16, rows: u16) -> Logo<'static> {
    brand_logo(id, name, cols, rows, true)
}

fn brand_logo(id: &str, name: &str, cols: u16, rows: u16, is_provider: bool) -> Logo<'static> {
    let logo = Logo::new(id.to_owned(), name);
    FRAME.with_borrow(|frame| {
        let Some(graphics) = frame else { return logo };
        let mark = is_provider.then(|| provider(id, graphics.light)).flatten();
        match graphics.show {
            LogoShow::Pictures if valid_size(cols, rows) => {
                let picture = mark
                    .map(|m| (m.key(), m.png()))
                    .or_else(|| catalog::lookup(id, graphics.light));
                if let Some((key, png)) = picture
                    && let Some(id) = graphics.with_shelf(|s| s.id(key, png, cols, rows))
                {
                    return logo.picture(Picture::Kitty(id)).show(LogoShow::Pictures);
                }
            }
            LogoShow::Dots if cols >= 6 && rows >= 3 => {
                if let Some(art) = mark.and_then(Mark::dots) {
                    return logo.art(art).show(LogoShow::Dots);
                }
            }
            _ => {}
        }
        logo
    })
}
