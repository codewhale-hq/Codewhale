use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use codewhale_palette as palette;
use ratatui::style::Style;
use ratatui::text::Span;
use syntect::easy::HighlightLines;

use crate::markdown_render::{
    find_code_syntax, selected_syntax_theme, syntax_color_depth, syntax_set,
    syntax_style_to_ratatui_with_depth,
};

const MAX_CACHE_ENTRIES: usize = 256;
const MAX_CACHE_BYTES: usize = 4 * 1024 * 1024;
const MAX_ENTRY_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct HighlightCacheKey {
    language: String,
    lines: Vec<String>,
    base_style: Style,
    palette_mode: u8,
    color_depth: u8,
}

struct CacheEntry {
    spans: Arc<Vec<Vec<Span<'static>>>>,
    bytes: usize,
    last_used: u64,
}

#[derive(Default)]
struct HighlightBlockCache {
    entries: HashMap<HighlightCacheKey, CacheEntry>,
    total_bytes: usize,
    clock: u64,
    #[cfg(any(test, feature = "test-support"))]
    misses: u64,
}

impl HighlightBlockCache {
    fn next_tick(&mut self) -> u64 {
        self.clock = self.clock.wrapping_add(1);
        self.clock
    }

    fn get(&mut self, key: &HighlightCacheKey) -> Option<Arc<Vec<Vec<Span<'static>>>>> {
        let tick = self.next_tick();
        let entry = self.entries.get_mut(key)?;
        entry.last_used = tick;
        Some(Arc::clone(&entry.spans))
    }

    fn insert_sized(
        &mut self,
        key: HighlightCacheKey,
        spans: Arc<Vec<Vec<Span<'static>>>>,
        entry_bytes: usize,
    ) {
        if entry_bytes > MAX_ENTRY_BYTES {
            return;
        }
        if let Some(old) = self.entries.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
        }
        while !self.entries.is_empty()
            && (self.entries.len() >= MAX_CACHE_ENTRIES
                || self.total_bytes.saturating_add(entry_bytes) > MAX_CACHE_BYTES)
        {
            self.evict_oldest();
        }
        let tick = self.next_tick();
        self.total_bytes = self.total_bytes.saturating_add(entry_bytes);
        self.entries.insert(
            key,
            CacheEntry {
                spans,
                bytes: entry_bytes,
                last_used: tick,
            },
        );
    }

    fn evict_oldest(&mut self) {
        let oldest = self
            .entries
            .iter()
            .min_by_key(|(_, entry)| entry.last_used)
            .map(|(key, _)| key.clone());
        if let Some(key) = oldest
            && let Some(removed) = self.entries.remove(&key)
        {
            self.total_bytes = self.total_bytes.saturating_sub(removed.bytes);
        }
    }
}

thread_local! {
    static HIGHLIGHT_CACHE: RefCell<HighlightBlockCache> = RefCell::new(HighlightBlockCache::default());
}

fn palette_mode_tag(mode: palette::PaletteMode) -> u8 {
    match mode {
        palette::PaletteMode::Dark => 0,
        palette::PaletteMode::Light => 1,
        palette::PaletteMode::Grayscale => 2,
        palette::PaletteMode::SolarizedLight => 3,
    }
}

fn color_depth_tag(depth: palette::ColorDepth) -> u8 {
    match depth {
        palette::ColorDepth::Monochrome => 0,
        palette::ColorDepth::Ansi16 => 1,
        palette::ColorDepth::Ansi256 => 2,
        palette::ColorDepth::TrueColor => 3,
    }
}

fn estimate_source_key_bytes(language: &str, lines: &[&str]) -> usize {
    language
        .len()
        .saturating_add(
            lines
                .iter()
                .map(|line| line.len().saturating_add(24))
                .sum::<usize>(),
        )
        .saturating_add(64)
}

fn estimate_entry_bytes(key: &HighlightCacheKey, spans: &[Vec<Span<'static>>]) -> usize {
    let key_bytes =
        key.language.len() + key.lines.iter().map(|line| line.len() + 24).sum::<usize>() + 64;
    let span_bytes = spans
        .iter()
        .map(|line| {
            24 + line
                .iter()
                .map(|span| span.content.len() + 48)
                .sum::<usize>()
        })
        .sum::<usize>();
    key_bytes.saturating_add(span_bytes)
}

pub(crate) fn highlight_code_block(
    language: Option<&str>,
    lines: &[&str],
    base_style: Style,
    palette_mode: palette::PaletteMode,
) -> Vec<Vec<Span<'static>>> {
    highlight_code_block_with_depth(
        language,
        lines,
        base_style,
        palette_mode,
        syntax_color_depth(),
    )
}

pub(crate) fn highlight_code_block_with_depth(
    language: Option<&str>,
    lines: &[&str],
    base_style: Style,
    palette_mode: palette::PaletteMode,
    color_depth: palette::ColorDepth,
) -> Vec<Vec<Span<'static>>> {
    let plain_style = base_style.fg(palette::TEXT_TOOL_OUTPUT);
    let Some(lang) = language else {
        return lines
            .iter()
            .map(|line| vec![Span::styled((*line).to_string(), plain_style)])
            .collect();
    };
    let Some(syntax) = find_code_syntax(lang) else {
        return lines
            .iter()
            .map(|line| vec![Span::styled((*line).to_string(), plain_style)])
            .collect();
    };

    if estimate_source_key_bytes(&syntax.name, lines) > MAX_ENTRY_BYTES {
        #[cfg(any(test, feature = "test-support"))]
        HIGHLIGHT_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            cache.misses = cache.misses.saturating_add(1);
        });
        return highlight_code_block_uncached_with_syntax(
            syntax,
            lines,
            base_style,
            palette_mode,
            color_depth,
        );
    }

    let key = HighlightCacheKey {
        language: syntax.name.clone(),
        lines: lines.iter().map(|line| (*line).to_owned()).collect(),
        base_style,
        palette_mode: palette_mode_tag(palette_mode),
        color_depth: color_depth_tag(color_depth),
    };

    if let Some(hit) = HIGHLIGHT_CACHE.with(|cache| cache.borrow_mut().get(&key)) {
        return (*hit).clone();
    }

    let output = highlight_code_block_uncached_with_syntax(
        syntax,
        lines,
        base_style,
        palette_mode,
        color_depth,
    );
    let entry_bytes = estimate_entry_bytes(&key, &output);
    HIGHLIGHT_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        #[cfg(any(test, feature = "test-support"))]
        {
            cache.misses = cache.misses.saturating_add(1);
        }
        if entry_bytes <= MAX_ENTRY_BYTES {
            cache.insert_sized(key, Arc::new(output.clone()), entry_bytes);
        }
    });
    output
}

fn highlight_code_block_uncached_with_syntax(
    syntax: &'static syntect::parsing::SyntaxReference,
    lines: &[&str],
    base_style: Style,
    palette_mode: palette::PaletteMode,
    color_depth: palette::ColorDepth,
) -> Vec<Vec<Span<'static>>> {
    let plain_style = base_style.fg(palette::TEXT_TOOL_OUTPUT);
    let syntaxes = syntax_set();
    let mut highlighter = HighlightLines::new(syntax, selected_syntax_theme(palette_mode));
    lines
        .iter()
        .map(|line| match highlighter.highlight_line(line, syntaxes) {
            Ok(ranges) if !ranges.is_empty() => ranges
                .into_iter()
                .map(|(style, text)| {
                    Span::styled(
                        text.to_string(),
                        syntax_style_to_ratatui_with_depth(
                            style,
                            base_style,
                            palette_mode,
                            color_depth,
                        ),
                    )
                })
                .collect(),
            _ => vec![Span::styled((*line).to_string(), plain_style)],
        })
        .collect()
}

#[cfg(any(test, feature = "test-support"))]
#[must_use]
pub fn highlight_cache_miss_count() -> u64 {
    HIGHLIGHT_CACHE.with(|cache| cache.borrow().misses)
}

#[cfg(any(test, feature = "test-support"))]
pub fn reset_highlight_cache() {
    HIGHLIGHT_CACHE.with(|cache| {
        *cache.borrow_mut() = HighlightBlockCache::default();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown_render::{parse, render_parsed_tagged_with_palette};
    use ratatui::style::Color;

    #[test]
    fn cached_output_matches_uncached_across_palettes_depths_and_widths() {
        reset_highlight_cache();
        let source = "```rust\nfn fib(n: u64) -> u64 {\n    if n < 2 { n } else { fib(n - 1) + fib(n - 2) }\n}\n```\n";
        let parsed = parse(source);
        let syntax = find_code_syntax("rust").expect("rust syntax available");
        let code_lines = [
            "fn fib(n: u64) -> u64 {",
            "    if n < 2 { n } else { fib(n - 1) + fib(n - 2) }",
            "}",
        ];
        let base_styles = [
            Style::default(),
            Style::default().bg(Color::Rgb(16, 20, 24)),
        ];
        let palettes = [
            palette::PaletteMode::Dark,
            palette::PaletteMode::Light,
            palette::PaletteMode::Grayscale,
            palette::PaletteMode::SolarizedLight,
        ];
        let depths = [
            palette::ColorDepth::Monochrome,
            palette::ColorDepth::Ansi16,
            palette::ColorDepth::Ansi256,
            palette::ColorDepth::TrueColor,
        ];

        for base_style in base_styles {
            for mode in palettes {
                for depth in depths {
                    let expected = highlight_code_block_uncached_with_syntax(
                        syntax,
                        &code_lines,
                        base_style,
                        mode,
                        depth,
                    );
                    let misses_before = highlight_cache_miss_count();
                    let first = highlight_code_block_with_depth(
                        Some("rust"),
                        &code_lines,
                        base_style,
                        mode,
                        depth,
                    );
                    let second = highlight_code_block_with_depth(
                        Some("rust"),
                        &code_lines,
                        base_style,
                        mode,
                        depth,
                    );
                    assert_eq!(first, expected);
                    assert_eq!(second, expected);
                    assert_eq!(highlight_cache_miss_count(), misses_before + 1);
                }
            }
        }

        reset_highlight_cache();
        let dark_80 = render_parsed_tagged_with_palette(
            &parsed,
            80,
            Style::default(),
            palette::PaletteMode::Dark,
        );
        let dark_40 = render_parsed_tagged_with_palette(
            &parsed,
            40,
            Style::default(),
            palette::PaletteMode::Dark,
        );
        assert_eq!(highlight_cache_miss_count(), 1);
        let light_80 = render_parsed_tagged_with_palette(
            &parsed,
            80,
            Style::default(),
            palette::PaletteMode::Light,
        );
        assert_eq!(highlight_cache_miss_count(), 2);
        assert_ne!(
            dark_80.iter().map(|l| &l.line).collect::<Vec<_>>(),
            light_80.iter().map(|l| &l.line).collect::<Vec<_>>()
        );
        assert!(dark_40.len() >= dark_80.len());
    }

    #[test]
    fn cache_evicts_oldest_entries_beyond_bounds_and_skips_oversized_blocks() {
        reset_highlight_cache();
        let base_style = Style::default();
        for idx in 0..(MAX_CACHE_ENTRIES + 8) {
            let line = format!("let value_{idx} = {idx};");
            let _ = highlight_code_block_with_depth(
                Some("rust"),
                &[line.as_str()],
                base_style,
                palette::PaletteMode::Dark,
                palette::ColorDepth::TrueColor,
            );
        }
        let len = HIGHLIGHT_CACHE.with(|cache| cache.borrow().entries.len());
        assert!(len <= MAX_CACHE_ENTRIES);

        let misses_before_recheck = highlight_cache_miss_count();
        let _ = highlight_code_block_with_depth(
            Some("rust"),
            &["let value_0 = 0;"],
            base_style,
            palette::PaletteMode::Dark,
            palette::ColorDepth::TrueColor,
        );
        assert_eq!(highlight_cache_miss_count(), misses_before_recheck + 1);

        let huge_line = "a".repeat(MAX_ENTRY_BYTES + 1024);
        let _ = highlight_code_block_with_depth(
            Some("rust"),
            &[huge_line.as_str()],
            base_style,
            palette::PaletteMode::Dark,
            palette::ColorDepth::TrueColor,
        );
        let bytes = HIGHLIGHT_CACHE.with(|cache| cache.borrow().total_bytes);
        assert!(bytes <= MAX_CACHE_BYTES);
    }
}
