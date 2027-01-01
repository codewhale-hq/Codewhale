use super::*;
use codewhale_ratatui::{
    Caps, DockIcon, DockIconKind, Logo, Paint, WorkbarPanel, detect::Appearance,
};
use ratatui::{buffer::Buffer, layout::Rect};

fn theme() -> Theme {
    Theme::new(Caps {
        depth: codewhale_ratatui::color::ColorDepth::TrueColor,
        appearance: Appearance::Dark,
        ascii: false,
    })
}

fn painted(logo: Logo<'_>, cols: u16, rows: u16) -> Buffer {
    let mut buf = Buffer::empty(Rect::new(0, 0, cols, rows));
    logo.show(logo_show()).paint(buf.area, &mut buf, &theme());
    buf
}

#[test]
fn capability_matrix_respects_multiplexers_and_color_limits() {
    use ColorDepth::{Ansi16, Ansi256, Monochrome, TrueColor};
    use LogoShow::{Dots, Letters, Pictures};

    let show = |depth, ascii, env: &[(&str, &str)]| {
        detect(depth, ascii, |key| {
            env.iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.to_string())
        })
    };
    let ghostty = ("TERM_PROGRAM", "Ghostty");
    for depth in [TrueColor, Ansi256] {
        for env in [
            ghostty,
            ("TERM_PROGRAM", "kitty"),
            ("KITTY_WINDOW_ID", "7"),
            ("TERM", "xterm-kitty"),
            ("TERM", "xterm-ghostty"),
        ] {
            assert_eq!(show(depth, false, &[env]), Pictures);
        }
        for mux in [
            ("TMUX", "/tmp/session"),
            ("STY", "99"),
            ("TERM", "tmux-256color"),
            ("TERM", "screen"),
        ] {
            assert_eq!(show(depth, false, &[ghostty, mux]), Dots);
        }
        for program in ["iTerm.app", "WezTerm", "other"] {
            assert_eq!(show(depth, false, &[("TERM_PROGRAM", program)]), Dots);
        }
        assert_eq!(show(depth, true, &[ghostty]), Letters);
        assert_eq!(show(depth, false, &[ghostty, ("NO_COLOR", "1")]), Letters);
        assert_eq!(show(depth, false, &[ghostty, ("TERM", "dumb")]), Letters);
    }
    assert_eq!(show(Ansi16, false, &[ghostty]), Letters);
    assert_eq!(show(Monochrome, false, &[ghostty]), Letters);
    let limited = Theme::new(Caps {
        depth: codewhale_ratatui::color::ColorDepth::Ansi256,
        appearance: Appearance::Dark,
        ascii: false,
    });
    assert!(crate::tui::ocean::frame_look(limited).sea.is_none());
}

#[test]
fn pictures_use_the_reviewed_identity_and_fall_back_to_the_same_letters() {
    for show in [LogoShow::Pictures, LogoShow::Dots, LogoShow::Letters] {
        let _frame = Graphics::new(show).enter();
        let approved = [
            "codewhale",
            "arcee",
            "cerebras",
            "deepseek",
            "fireworks",
            "github",
            "groq",
            "lmstudio",
            "minimax",
            "mistral",
            "orcarouter",
            "qwen",
            "stepfun",
            "together",
            "xiaomi-mimo",
            "zai",
        ];
        for id in codewhale_config::ProviderKind::ALL
            .into_iter()
            .map(|p| p.as_str())
            .chain(approved)
            .chain([
                "openai",
                "anthropic",
                "xai",
                "google",
                "moonshot",
                "meta",
                "tencent",
                "xiaomi",
                "meituan",
                "openaiCodex",
                "openrouter-custom",
                "other",
                "huggingface",
                "openrouter",
                "DeepSeek",
                "deepseek-anthropic",
                "custom/deepseek",
            ])
        {
            let letters = painted(Logo::new(id, id), 6, 3);
            let maker = painted(maker_logo(id, id, 6, 3), 6, 3);
            let provider = painted(provider_logo(id, id, 6, 3), 6, 3);
            if approved.contains(&id) && show == LogoShow::Pictures {
                assert!(maker.content.iter().all(is_placeholder), "maker {id}");
                assert_eq!(maker, provider);
                continue;
            }
            assert_eq!(maker, letters, "maker {id}");
            match (id, show) {
                ("huggingface" | "openrouter", LogoShow::Pictures) => {
                    assert!(provider.content.iter().all(is_placeholder));
                }
                ("huggingface", LogoShow::Dots) => {
                    assert_ne!(provider, letters);
                    assert!(!provider.content.iter().any(is_placeholder));
                }
                _ => assert_eq!(provider, letters, "provider {id}"),
            }
        }
    }
}

#[test]
fn frame_scopes_do_not_leak_graphics_across_sessions_or_color_modes() {
    let pictures = Graphics::new(LogoShow::Pictures);
    let dots = Graphics::new(LogoShow::Dots);
    assert_eq!(logo_show(), LogoShow::Letters);
    {
        let _outer = pictures.frame(PaletteMode::Dark).enter();
        assert_eq!(logo_show(), LogoShow::Pictures);
        for (frame, expected) in [
            (dots.clone(), LogoShow::Dots),
            (pictures.frame(PaletteMode::Grayscale), LogoShow::Letters),
        ] {
            let _inner = frame.enter();
            assert_eq!(logo_show(), expected);
            assert!(
                !painted(provider_logo("openrouter", "OpenRouter", 2, 1), 2, 1)
                    .content
                    .iter()
                    .any(is_placeholder)
            );
        }
        assert_eq!(logo_show(), LogoShow::Pictures);
    }
    assert_eq!(logo_show(), LogoShow::Letters);
    let mut bytes = Vec::new();
    pictures.flush(&mut bytes).unwrap();
    assert!(bytes.is_empty());
}

#[test]
fn shelf_uploads_once_per_size_variant_and_session_and_retries_after_failure() {
    fn request(session: &Graphics, mode: PaletteMode, cols: u16, rows: u16) {
        let _frame = session.frame(mode).enter();
        let _ = provider_logo("openrouter", "OpenRouter", cols, rows);
    }
    let first = Graphics::new(LogoShow::Pictures);
    let second = Graphics::new(LogoShow::Pictures);
    let mut bytes = Vec::new();
    request(&first, PaletteMode::Dark, 2, 1);
    assert!(first.flush(&mut &mut [][..]).is_err());
    request(&first, PaletteMode::Dark, 2, 1);
    request(&first, PaletteMode::Dark, 2, 1);
    request(&first, PaletteMode::Light, 2, 1);
    request(&first, PaletteMode::Light, 8, 4);
    second.flush(&mut bytes).unwrap();
    assert!(bytes.is_empty());
    first.flush(&mut bytes).unwrap();
    assert_eq!(
        String::from_utf8_lossy(&bytes).matches("a=T,U=1").count(),
        3
    );
    bytes.clear();
    request(&first, PaletteMode::Dark, 2, 1);
    first.flush(&mut bytes).unwrap();
    assert!(bytes.is_empty());
    first.clear(&mut bytes).unwrap();
    assert_eq!(
        String::from_utf8_lossy(&bytes).matches("a=d,d=I").count(),
        3
    );
    bytes.clear();
    request(&first, PaletteMode::Dark, 2, 1);
    first.flush(&mut bytes).unwrap();
    assert!(bytes.starts_with(b"\x1b_Ga=T"));
}

#[test]
fn top_whale_uploads_once_per_session_and_reloads_after_clear() {
    assert_eq!(whale(theme()), None);
    for session in [
        Graphics::new(LogoShow::Pictures),
        Graphics::new(LogoShow::Pictures),
    ] {
        let _frame = session.clone().enter();
        let first = whale(theme()).expect("top whale");
        assert_eq!(whale(theme()), Some(first));
        let mut bytes = Vec::new();
        session.flush(&mut bytes).unwrap();
        let upload = String::from_utf8_lossy(&bytes);
        assert_eq!(upload.matches("a=T,U=1").count(), 1);
        assert!(upload.contains("c=2,r=1"));
        bytes.clear();
        {
            let _next = session.clone().enter();
            assert_eq!(whale(theme()), Some(first));
        }
        session.flush(&mut bytes).unwrap();
        assert!(bytes.is_empty());
        session.clear(&mut bytes).unwrap();
        assert_eq!(
            String::from_utf8_lossy(&bytes).matches("a=d,d=I").count(),
            1
        );
        bytes.clear();
        let next = whale(theme()).expect("whale after clear");
        assert_ne!(first, next);
        session.flush(&mut bytes).unwrap();
        assert_eq!(
            String::from_utf8_lossy(&bytes).matches("a=T,U=1").count(),
            1
        );
    }
    let _fallback = Graphics::new(LogoShow::Dots).enter();
    assert_eq!(whale(theme()), None);
}

#[test]
fn dock_shelf_quantizes_context_and_skips_inactive_rare_panels() {
    let session = Graphics::new(LogoShow::Pictures);
    let _frame = session.clone().enter();
    let draw = |fill, open| {
        let mut facts = [
            BarFact::panel(WorkbarPanel::Context, "50%")
                .icon(DockIcon::new(DockIconKind::Context).fill(fill)),
            BarFact::panel(WorkbarPanel::Jobs, ""),
        ];
        assert_eq!(decorate_bar(&mut facts, &theme(), open), LogoShow::Pictures);
        let mut bytes = Vec::new();
        session.flush(&mut bytes).unwrap();
        String::from_utf8_lossy(&bytes).matches("a=T,U=1").count()
    };
    assert_eq!(draw(0.50, None), 1);
    assert_eq!(draw(0.51, None), 0);
    assert_eq!(draw(0.80, Some(1)), 2);
    assert_eq!(draw(0.80, Some(1)), 0);
}

#[test]
fn provider_and_maker_slots_share_only_identical_art_and_size() {
    let session = Graphics::new(LogoShow::Pictures);
    let mut bytes = Vec::new();
    for mode in [PaletteMode::Light, PaletteMode::Dark] {
        let _frame = session.frame(mode).enter();
        let novita = painted(provider_logo("novita", "Novita", 2, 1), 2, 1);
        assert_eq!(
            novita.content.iter().all(is_placeholder),
            mode == PaletteMode::Light
        );
        let provider = painted(provider_logo("deepseek", "DeepSeek", 2, 1), 2, 1);
        let maker = painted(maker_logo("deepseek", "DeepSeek", 2, 1), 2, 1);
        assert_eq!(maker, provider);
        for (width, height) in [(6, 3), (8, 4)] {
            let logo = provider_logo("deepseek", "DeepSeek", width, height);
            let frame = painted(logo, width, height);
            assert!(frame.content.iter().all(is_placeholder));
        }
        for id in ["custom", "deepseek-proxy"] {
            let frame = painted(provider_logo(id, "DeepSeek", 2, 1), 2, 1);
            assert!(!frame.content.iter().any(is_placeholder));
        }
        assert!(
            !painted(maker_logo("deepseek", "DeepSeek", 1, 1), 1, 1)
                .content
                .iter()
                .any(is_placeholder)
        );
    }
    session.flush(&mut bytes).unwrap();
    assert_eq!(
        String::from_utf8_lossy(&bytes).matches("a=T,U=1").count(),
        7
    );
    bytes.clear();
    session.clear(&mut bytes).unwrap();
    assert_eq!(
        String::from_utf8_lossy(&bytes).matches("a=d,d=I").count(),
        7
    );
}
