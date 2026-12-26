use super::*;
use ratatui::style::Style;

fn visible_lines(lines: &[Line<'static>]) -> Vec<String> {
    lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect()
        })
        .collect()
}

/// Render `lines` into a fresh ratatui buffer at the given size.
fn buffer_of(lines: &[Line<'static>], width: u16, height: u16) -> ratatui::buffer::Buffer {
    use ratatui::widgets::{Paragraph, Widget};

    let area = ratatui::layout::Rect::new(0, 0, width, height);
    let mut buf = ratatui::buffer::Buffer::empty(area);
    Paragraph::new(lines.to_vec()).render(area, &mut buf);
    buf
}

/// True column indices in `buf` whose symbol is the `|` box-drawing
/// separator. Scanning columns (not string chars) matters: a wide grapheme
/// such as a keycap fills one cell and leaves the next empty, so a char
/// index over a flattened row would not be a column index.
fn border_columns(buf: &ratatui::buffer::Buffer, width: u16, y: u16) -> Vec<usize> {
    (0..width)
        .filter(|x| buf[(*x, y)].symbol() == "\u{2502}")
        .map(|x| x as usize)
        .collect()
}

/// Flatten one buffer row for assertion messages.
fn row_text(buf: &ratatui::buffer::Buffer, width: u16, y: u16) -> String {
    (0..width).map(|x| buf[(x, y)].symbol()).collect()
}

#[test]
fn keycap_table_puts_every_border_in_the_same_column() {
    // A cell that holds a keycap must not shift the separators after it.
    // `Line::width()` cannot see the drift because it sums span widths,
    // so compare the columns the buffer actually filled.
    let md = "| A | B |\n| --- | --- |\n\
              | 1\u{fe0f}\u{20e3} | x |\n| *\u{fe0f}\u{20e3} | y |\n\
              | #\u{fe0f}\u{20e3} | z |\n| plain | w |";
    let lines = render_markdown(md, 80, Style::default());
    let height = lines.len() as u16;
    let buf = buffer_of(&lines, 80, height);

    // Top and bottom borders use corner and tee glyphs, so compare only the
    // rows that carry a `|` separator against each other.
    let separated: Vec<(u16, Vec<usize>)> = (0..height)
        .map(|y| (y, border_columns(&buf, 80, y)))
        .filter(|(_, cols)| !cols.is_empty())
        .collect();
    assert!(
        separated.len() >= 3,
        "expected a header and data rows with separators"
    );
    let expected = separated[0].1.clone();
    for (y, cols) in &separated {
        assert_eq!(
            cols,
            &expected,
            "row {y} separators drifted: {:?}",
            row_text(&buf, 80, *y)
        );
    }

    // The separators alone cannot tell the two shapes apart: both the split
    // form (`*` plus a zero-width mark span) and the joined form advance the
    // buffer by the same number of columns, so assert the symbol too. Before
    // the fix this cell held a bare `*` and the keycap never reached the
    // terminal at all.
    let row_with_keycap = (0..height)
        .map(|y| (y, row_text(&buf, 80, y)))
        .find(|(_, text)| text.contains('*'))
        .map(|(y, _)| y);
    if let Some(y) = row_with_keycap {
        let symbols: Vec<&str> = (0..80).map(|x| buf[(x, y)].symbol()).collect();
        assert!(
            symbols.iter().any(|s| s.contains("\u{20e3}")),
            "row {y} lost the keycap: the cell holds {:?} instead of the \
             whole cluster, so the terminal would draw a bare `*`",
            symbols
                .iter()
                .filter(|s| !s.trim().is_empty())
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn escaped_star_keycap_stays_in_one_token() {
    // `\*️⃣` escapes the `*` of a keycap. Emitting that `*` on its own left
    // the two combining marks in a second span, which is the same split the
    // plain-text path had.
    let tokens = parse_inline_spans("\\*\u{fe0f}\u{20e3}", Style::default(), Style::default());
    assert_eq!(
        tokens.len(),
        1,
        "escaped keycap split into {:?}",
        tokens.iter().map(|t| t.text.as_str()).collect::<Vec<_>>()
    );
    assert_eq!(tokens[0].text, "*\u{fe0f}\u{20e3}");
}

#[test]
fn a_star_keycap_does_not_open_emphasis() {
    // `*️⃣abc*` must not italicise `abc`: the leading `*` belongs to the
    // keycap, so it cannot be an emphasis delimiter.
    let tokens = parse_inline_spans("*\u{fe0f}\u{20e3}abc*", Style::default(), Style::default());
    assert!(
        tokens
            .iter()
            .all(|t| !t.style.add_modifier.contains(Modifier::ITALIC)),
        "keycap `*` opened emphasis: {:?}",
        tokens.iter().map(|t| t.text.as_str()).collect::<Vec<_>>()
    );
    assert_eq!(tokens[0].text, "*\u{fe0f}\u{20e3}");
}

#[test]
fn backslash_escapes_yield_the_literal_punctuation() {
    let lines = render_markdown(
        "ID: computer\\-use 0\\.1\\.0 \\*not italic\\* trailing\\",
        80,
        Style::default(),
    );
    assert_eq!(
        visible_lines(&lines),
        vec!["ID: computer-use 0.1.0 *not italic* trailing\\"]
    );
}

fn rendered_fingerprint(lines: &[RenderedMarkdownLine]) -> Vec<String> {
    lines
        .iter()
        .map(|line| {
            format!(
                "{:?}|{:?}|{}|{}|{:?}",
                line.line,
                line.links,
                line.is_code,
                line.copy_prefix_width,
                line.copy_separator_after
            )
        })
        .collect()
}

fn update_incremental_render(
    cache: &mut IncrementalMarkdownRenderCache,
    rendered: &mut Vec<RenderedMarkdownLine>,
    source: &str,
    width: u16,
    palette_mode: palette::PaletteMode,
    verified_append: bool,
) {
    update_incremental_render_with_style(
        cache,
        rendered,
        source,
        width,
        Style::default(),
        palette_mode,
        verified_append,
    );
}

fn update_incremental_render_with_style(
    cache: &mut IncrementalMarkdownRenderCache,
    rendered: &mut Vec<RenderedMarkdownLine>,
    source: &str,
    width: u16,
    base_style: Style,
    palette_mode: palette::PaletteMode,
    verified_append: bool,
) {
    let delta = cache.update(source, width, base_style, palette_mode, verified_append);
    rendered.truncate(delta.replace_from);
    rendered.extend(delta.lines);
}

#[test]
fn incremental_render_is_exact_and_linear_for_unicode_fences_and_tables() {
    let mut cache = IncrementalMarkdownRenderCache::default();
    let mut rendered = Vec::new();
    let mut source = String::new();
    let chunks = 80usize;

    for index in 0..chunks {
        source.push_str(&format!(
            "## 段落 {index}\nUnicode e\u{301} 世界 🚀\n```rust\nlet 値_{index}: usize = {index}; // 注釈\n```\n| key | value |\n|---|---|\n| {index} | 世界 |\n\n"
        ));
        update_incremental_render(
            &mut cache,
            &mut rendered,
            &source,
            96,
            palette::PaletteMode::Dark,
            index > 0,
        );
        let cold = render_markdown_tagged_with_palette(
            &source,
            96,
            Style::default(),
            palette::PaletteMode::Dark,
        );
        assert_eq!(
            rendered_fingerprint(&rendered),
            rendered_fingerprint(&cold),
            "incremental output diverged after chunk {index}"
        );
    }

    let work = cache.work();
    let parsed = reference_parse(&source);
    assert_eq!(work.classified_lines as usize, source.lines().count());
    assert_eq!(work.stable_blocks_rendered as usize, parsed.blocks.len());
    assert_eq!(work.tail_blocks_rendered, 0);
    assert_eq!(work.invalidations, 1);
}

#[test]
fn incremental_render_invalidates_on_mutation_width_theme_and_style() {
    let mut cache = IncrementalMarkdownRenderCache::default();
    let mut rendered = Vec::new();
    let mut source = "alpha\n```rust\nlet value = 1;\n```\n".to_string();
    update_incremental_render(
        &mut cache,
        &mut rendered,
        &source,
        80,
        palette::PaletteMode::Dark,
        false,
    );

    source.push_str("tail 世界\n");
    update_incremental_render(
        &mut cache,
        &mut rendered,
        &source,
        80,
        palette::PaletteMode::Dark,
        true,
    );

    source.replace_range(..5, "ALPHA");
    update_incremental_render(
        &mut cache,
        &mut rendered,
        &source,
        80,
        palette::PaletteMode::Dark,
        false,
    );
    let mutated = render_markdown_tagged_with_palette(
        &source,
        80,
        Style::default(),
        palette::PaletteMode::Dark,
    );
    assert_eq!(
        rendered_fingerprint(&rendered),
        rendered_fingerprint(&mutated)
    );

    update_incremental_render(
        &mut cache,
        &mut rendered,
        &source,
        37,
        palette::PaletteMode::Dark,
        true,
    );
    update_incremental_render(
        &mut cache,
        &mut rendered,
        &source,
        37,
        palette::PaletteMode::Light,
        true,
    );

    let changed_style = Style::default().add_modifier(Modifier::ITALIC);
    update_incremental_render_with_style(
        &mut cache,
        &mut rendered,
        &source,
        37,
        changed_style,
        palette::PaletteMode::Light,
        true,
    );
    let rethemed = render_markdown_tagged_with_palette(
        &source,
        37,
        changed_style,
        palette::PaletteMode::Light,
    );
    assert_eq!(
        rendered_fingerprint(&rendered),
        rendered_fingerprint(&rethemed)
    );
    assert_eq!(cache.work().invalidations, 5);
}

#[test]
fn incremental_render_drops_committed_source_without_a_large_answer_cliff() {
    let line = format!("{}\n", "x".repeat(16 * 1024));
    let mut source = String::new();
    let mut cache = IncrementalMarkdownRenderCache::default();
    let mut rendered = Vec::new();

    for index in 0..80 {
        source.push_str(&line);
        update_incremental_render(
            &mut cache,
            &mut rendered,
            &source,
            u16::MAX,
            palette::PaletteMode::Dark,
            index > 0,
        );
        assert_eq!(cache.retained_source_bytes(), 0);
    }

    assert!(source.len() > 1024 * 1024);
    assert_eq!(cache.retained_source_bytes(), 0);
    assert_eq!(cache.work().classified_lines, 80);
    assert_eq!(cache.work().stable_blocks_rendered, 80);
    assert_eq!(cache.work().invalidations, 1);
}

#[test]
fn verified_append_resume_rejects_a_rewritten_committed_prefix() {
    // #6196: the streaming cache consumes the latex-rendered projection
    // of the raw stream. While a `\[` display block is open,
    // `render_latex_in_text` passes it through as literal text and the
    // incremental cache commits those lines. When the closing `\]`
    // finally arrives the rendered form rewrites the *committed* bytes
    // even though the raw stream only appended, so the append receipt
    // stays valid and only a content-aware committed-prefix check can
    // see the rewrite. A length-only check resumed from the stale lines
    // and the un-rendered opener stuck in the cell forever. The strings
    // below are the projections the latex layer produces for that
    // sequence.
    let mut cache = IncrementalMarkdownRenderCache::default();
    let mut rendered = Vec::new();
    // Beat 1: raw stream `para\n\[ \alpha\n` — the open block passes
    // through literally and its complete line is committed.
    update_incremental_render(
        &mut cache,
        &mut rendered,
        "para\n\\[ \\alpha\n",
        80,
        palette::PaletteMode::Dark,
        false,
    );
    assert_eq!(cache.work().invalidations, 1);

    // Beat 2: the raw stream appended `\]` plus more prose; the
    // projection rewrites the committed line and grows past its old
    // length, so the resume guard cannot rely on length alone.
    let closed = "para\nα\nthe identity holds for every pair of terms\n";
    update_incremental_render(
        &mut cache,
        &mut rendered,
        closed,
        80,
        palette::PaletteMode::Dark,
        true,
    );
    assert_eq!(
        cache.work().invalidations,
        2,
        "rewriting committed bytes must invalidate the resume"
    );
    let cold = render_markdown_tagged_with_palette(
        closed,
        80,
        Style::default(),
        palette::PaletteMode::Dark,
    );
    assert_eq!(
        rendered_fingerprint(&rendered),
        rendered_fingerprint(&cold),
        "the re-render must match a cold render of the closed form"
    );
    assert!(
        !rendered.iter().any(|line| {
            line.line
                .spans
                .iter()
                .any(|span| span.content.contains("\\["))
        }),
        "the stale literal latex opener must not survive the close"
    );
}

#[test]
fn underscores_inside_identifiers_render_as_literal_text() {
    // Regression for PR #1455 / @tiger-dog: previously the inline
    // markdown parser ate the underscore in `codewhale_tui` because
    // it matched the `_italic_` pattern without a CommonMark-style
    // boundary check. The closing `_` followed by `t` (a letter)
    // must now be treated as part of the identifier, not as
    // markup. The same rule applies to `*` so identifiers like
    // `crate*foo` round-trip cleanly.
    let cases = [
        "crate codewhale_tui handles approvals",
        "see foo_bar_baz for details",
        "look at *not_emphasised*tail",
    ];
    for source in cases {
        let parsed = parse(source);
        let rendered: String = render_parsed(&parsed, 80, Style::default())
            .iter()
            .flat_map(|line| line.spans.iter().map(|span| span.content.as_ref()))
            .collect();
        // The original identifier (with underscores intact) must
        // appear in the rendered output. We don't assert on style
        // here — that's an implementation detail; we assert on
        // the user-visible character sequence.
        for token in source.split_whitespace().filter(|t| t.contains('_')) {
            assert!(
                rendered.contains(token),
                "identifier {token:?} must survive markdown rendering of {source:?}; got {rendered:?}"
            );
        }
    }
}

#[test]
fn underscore_emphasis_does_not_open_mid_word_across_math_subscripts() {
    // #6042: the closing-side guard alone let `b_p` open emphasis and
    // `t_?` close it, italicizing 60 characters of prose. CommonMark
    // forbids an intraword `_` from opening emphasis.
    let source = "[t_, b_p]. Actually — hold on, do we even tile all the way from t_?";
    let lines = render_parsed(&parse(source), 200, Style::default());
    let italic: Vec<&str> = lines
        .iter()
        .flat_map(|line| line.spans.iter())
        .filter(|span| span.style.add_modifier.contains(Modifier::ITALIC))
        .map(|span| span.content.as_ref())
        .collect();
    assert!(
        italic.is_empty(),
        "math subscripts must not open emphasis; italic spans: {italic:?}"
    );

    // A properly flanked `_italic_` run still renders italic…
    let flanked = render_parsed(&parse("an _emphasised_ word"), 80, Style::default());
    assert!(
        flanked
            .iter()
            .flat_map(|line| line.spans.iter())
            .any(|span| span.style.add_modifier.contains(Modifier::ITALIC)
                && span.content.as_ref() == "emphasised"),
        "a flanked _italic_ run must still render italic"
    );
    // …and after punctuation it still opens.
    let after_punct = render_parsed(&parse("word (_also_)"), 80, Style::default());
    assert!(
        after_punct
            .iter()
            .flat_map(|line| line.spans.iter())
            .any(|span| span.style.add_modifier.contains(Modifier::ITALIC)
                && span.content.as_ref() == "also"),
        "a _ run after punctuation must still open"
    );
}

#[test]
fn render_markdown_matches_parse_then_render() {
    let source =
        "# Title\n\nA paragraph with a https://example.com link.\n\n- one\n- two\n```\ncode\n```";
    let direct = render_markdown(source, 80, Style::default())
        .iter()
        .flat_map(|l| l.spans.iter().map(|s| s.content.as_ref()))
        .collect::<String>();
    let parsed = parse(source);
    let two_step = render_parsed(&parsed, 80, Style::default())
        .iter()
        .flat_map(|l| l.spans.iter().map(|s| s.content.as_ref()))
        .collect::<String>();
    assert_eq!(direct, two_step);
}

#[test]
fn render_plain_text_preserves_literal_markdown_and_spacing() {
    let source = "  # heading\n- item\n   \nhello    world\n";
    let lines = render_plain_text(source, 80, Style::default());

    assert_eq!(
        visible_lines(&lines),
        vec!["  # heading", "- item", "   ", "hello    world", ""]
    );
}

#[test]
fn render_plain_text_wraps_without_collapsing_spaces() {
    let source = "alpha    beta gamma";
    let lines = render_plain_text(source, 12, Style::default());
    for width in rendered_widths(&lines) {
        assert!(width <= 12, "rendered width {width} exceeds budget");
    }

    let combined = visible_lines(&lines).join("");
    assert_eq!(combined, source);
}

#[test]
fn render_plain_text_breaks_overlong_words() {
    let source = "x".repeat(40);
    let lines = render_plain_text(&source, 9, Style::default());
    for width in rendered_widths(&lines) {
        assert!(width <= 9, "rendered width {width} exceeds budget");
    }

    let combined = visible_lines(&lines).join("");
    assert_eq!(combined, source);
}

#[test]
fn parse_is_width_independent() {
    // Same source, two parses, must produce identical AST. (Sanity:
    // parse must not depend on hidden global state like terminal width.)
    let source = "Hello\n\n## Heading\n- list\n";
    let a = parse(source);
    let b = parse(source);
    assert_eq!(a, b);
}

#[test]
fn render_parsed_word_wrap_changes_with_width() {
    // The same AST must produce different layouts at different widths;
    // otherwise the split is decorative, not functional.
    let parsed = parse("alpha beta gamma delta epsilon zeta");
    let wide = render_parsed(&parsed, 80, Style::default());
    let narrow = render_parsed(&parsed, 10, Style::default());
    assert!(
        narrow.len() > wide.len(),
        "narrow should produce more lines"
    );
}

#[test]
fn parse_invocations_increment() {
    // Counter is thread-local, so concurrent tests calling `parse()`
    // can't pollute each other.
    reset_parse_invocation_count();
    let _ = parse("hello\n");
    let _ = parse("world\n");
    assert_eq!(parse_invocation_count(), 2);
}

#[test]
fn render_parsed_does_not_call_parse() {
    // Width-only changes must hit only the render path. This is the
    // perf invariant CX#6 was filed for.
    let parsed = parse("multiline\nsource\nwith several\nlines\n");
    reset_parse_invocation_count();
    let _ = render_parsed(&parsed, 80, Style::default());
    let _ = render_parsed(&parsed, 40, Style::default());
    let _ = render_parsed(&parsed, 20, Style::default());
    assert_eq!(
        parse_invocation_count(),
        0,
        "render_parsed must not call parse"
    );
}

// -----------------------------------------------------------------
//  #3897 — streaming re-parse is incremental, not quadratic
// -----------------------------------------------------------------

/// Markdown corpus chosen to hit every carry-state transition the parser
/// has: fences opened and closed across chunk boundaries, an unterminated
/// fence, headings, nested lists, tables, rules, blanks, CRLF, and CJK.
fn streaming_corpus() -> Vec<&'static str> {
    vec![
        "# Title\n\nSome prose that wraps.\n\n- alpha\n- beta\n",
        "text\n```rust\nlet x = 1;\nlet y = 2;\n```\nafter\n",
        "```\nunterminated fence never closes\nstill inside\n",
        "| a | b |\n|---|---|\n| 1 | 2 |\n\n---\n\ndone\n",
        "1. one\n2. two\n   * nested\n\n## Sub\n\n***\n",
        "混合 CJK 内容\n\n```python\nprint(\"中文\")\n```\n尾部\n",
        "crlf lines\r\nsecond\r\n\r\n```go\nfmt.Println()\r\n```\r\n",
        "no trailing newline at all",
        "",
    ]
}

/// The acceptance guarantee: streaming a message chunk by chunk produces,
/// at every intermediate prefix, exactly what a full re-parse of that
/// prefix produces. Byte-for-byte on the AST, so a divergence in any field
/// of any block fails here rather than showing up as a render artifact.
#[test]
fn incremental_parse_matches_a_full_reparse_at_every_prefix() {
    for source in streaming_corpus() {
        // Grow one byte at a time (respecting char boundaries) — the
        // worst case for a parser that commits too eagerly.
        for end in 0..=source.len() {
            if !source.is_char_boundary(end) {
                continue;
            }
            let prefix = &source[..end];
            let streamed = parse(prefix);

            // A cold parser is the reference: no memo, no resumption.
            let mut cold = ParseState::default();
            cold.commit_complete_lines(prefix);
            let reference = cold.snapshot(prefix);

            assert_eq!(
                streamed, reference,
                "prefix {end} of {source:?} diverged from a full re-parse"
            );
        }
    }
}

/// The performance guarantee: work per chunk must not grow with the
/// message. Counted in lines actually classified, which is the quantity
/// that was quadratic — the old code re-classified every line on every
/// chunk.
#[test]
fn streaming_does_not_reclassify_committed_lines() {
    let chunk = "a line of prose\n";
    let chunks = 400;

    let mut content = String::new();
    let mut state = ParseState::default();
    let mut total_committed = 0usize;

    for _ in 0..chunks {
        content.push_str(chunk);
        assert!(
            state.can_resume_from(&content),
            "an append-only stream must always be resumable"
        );
        let before = state.blocks.len();
        state.commit_complete_lines(&content);
        total_committed += state.blocks.len() - before;
    }

    // Quadratic would be chunks * (chunks + 1) / 2 = 80,200 classifications.
    assert_eq!(
        total_committed, chunks,
        "each line must be classified exactly once across the whole stream"
    );
    assert_eq!(state.blocks.len(), chunks);
}

/// Resumption is verified, never assumed. Content that does not extend the
/// committed prefix must fall back to a full parse rather than splice
/// unrelated blocks together.
#[test]
fn a_changed_prefix_is_not_resumable() {
    let mut state = ParseState::default();
    state.commit_complete_lines("first line\nsecond line\n");

    assert!(state.can_resume_from("first line\nsecond line\nthird\n"));
    // Earlier bytes rewritten.
    assert!(!state.can_resume_from("FIRST line\nsecond line\nthird\n"));
    // Buffer shrank (a different, shorter cell).
    assert!(!state.can_resume_from("first line\n"));
    // Entirely unrelated content.
    assert!(!state.can_resume_from("something else\n"));
}

/// Interleaving two different sources through the shared memo must not
/// contaminate either — this is the multi-cell render-loop case.
#[test]
fn interleaved_sources_do_not_contaminate_each_other() {
    let a = "# Alpha\n\nalpha body\n";
    let b = "```rust\nlet b = 1;\n```\n";
    for _ in 0..5 {
        assert_eq!(parse(a), reference_parse(a));
        assert_eq!(parse(b), reference_parse(b));
    }
}

fn reference_parse(content: &str) -> ParsedMarkdown {
    let mut cold = ParseState::default();
    cold.commit_complete_lines(content);
    cold.snapshot(content)
}

#[test]
fn fenced_code_block_collected_in_parse() {
    let parsed = parse("text\n```rust\ncode line one\ncode line two\n```\nmore\n");
    let blocks = &parsed.blocks;
    // text paragraph, two code lines, more paragraph (fences are dropped)
    let code_lines: Vec<_> = blocks
        .iter()
        .filter_map(|b| match b {
            Block::Code {
                line,
                language,
                block_id,
            } => Some((line.as_str(), language.as_deref(), *block_id)),
            _ => None,
        })
        .collect();
    assert_eq!(
        code_lines,
        vec![
            ("code line one", Some("rust"), 1),
            ("code line two", Some("rust"), 1),
        ]
    );
}

#[test]
fn adjacent_code_fences_keep_distinct_highlighter_state() {
    let parsed = parse("```rust\n/* open\n```\n```rust\nlet x = 1;\n```\n");
    let ids = parsed
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Code { block_id, .. } => Some(*block_id),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(ids, vec![1, 2]);
}

#[test]
fn printable_ascii_code_wraps_like_any_other_code() {
    let bold = Style::default().bold();
    for spans in [
        vec![Span::raw("")],
        vec![Span::raw("abcdefghij")],
        vec![
            Span::raw("ab"),
            Span::raw("cdefg"),
            Span::styled("hi", bold),
        ],
        vec![
            Span::raw("漢a"),
            Span::raw("bcd"),
            Span::raw("\tz"),
            Span::raw("~ !"),
        ],
        vec![
            Span::styled("abc漢", bold),
            Span::raw("def"),
            Span::raw("漢"),
        ],
    ] {
        for width in 1..16 {
            let available = width.max(3) - 2;
            let mut expected = vec![String::new()];
            let mut column = 0;
            for grapheme in spans.iter().flat_map(|span| span.content.graphemes(true)) {
                if column > 0 && column + markdown_grapheme_width(grapheme, column) > available {
                    expected.push(String::new());
                    column = 0;
                }
                expected.last_mut().unwrap().push_str(grapheme);
                column += markdown_grapheme_width(grapheme, column);
            }
            let rows = render_wrapped_code_spans_tagged(spans.clone(), width);
            let text = rows
                .iter()
                .map(|row| row.line.to_string()[2..].to_string())
                .collect::<Vec<_>>();
            assert_eq!(text, expected, "width {width}: {spans:?}");
            for row in &rows {
                let styles = row.line.spans[1..].iter().map(|span| span.style);
                assert!(
                    styles.clone().zip(styles.skip(1)).all(|(a, b)| a != b),
                    "neighbours of one style stay one span"
                );
            }
        }
    }
}

#[test]
fn rust_fence_respects_terminal_color_depth_without_reserved_rgb() {
    let rendered = render_markdown_tagged(
        "```rust\nfn main() {\n    let answer: u32 = 42; // comment\n}\n```",
        100,
        Style::default(),
    );
    let colors = rendered
        .iter()
        .flat_map(|line| line.line.spans.iter())
        .filter_map(|span| span.style.fg)
        .collect::<std::collections::HashSet<_>>();
    if syntax_color_depth() == palette::ColorDepth::Monochrome {
        assert_eq!(colors, [Color::Reset].into(), "NO_COLOR: {colors:?}");
    } else {
        assert!(colors.len() > 1, "expected syntax colors, got: {colors:?}");
    }
    for color in colors {
        assert_ne!(color, palette::WHALE_HUMAN);
        assert_ne!(color, palette::WHALE_LIVE);
        assert_ne!(color, palette::WHALE_ACTION);
        assert_ne!(color, palette::WHALE_ERROR);
    }
}

#[test]
fn syntax_colors_use_existing_depth_quantizer_and_grayscale_path() {
    assert!(matches!(
        syntax_rgb_to_terminal_color(
            120,
            80,
            200,
            palette::PaletteMode::Dark,
            palette::ColorDepth::Ansi256,
        ),
        Color::Indexed(_)
    ));
    assert!(matches!(
        syntax_rgb_to_terminal_color(
            120,
            80,
            200,
            palette::PaletteMode::Dark,
            palette::ColorDepth::Ansi16,
        ),
        Color::Black
            | Color::Red
            | Color::Green
            | Color::Yellow
            | Color::Blue
            | Color::Magenta
            | Color::Cyan
            | Color::Gray
            | Color::DarkGray
            | Color::LightRed
            | Color::LightGreen
            | Color::LightYellow
            | Color::LightBlue
            | Color::LightMagenta
            | Color::LightCyan
            | Color::White
    ));
    let gray = syntax_rgb_to_terminal_color(
        120,
        80,
        200,
        palette::PaletteMode::Grayscale,
        palette::ColorDepth::TrueColor,
    );
    assert!(matches!(gray, Color::Rgb(r, g, b) if r == g && g == b));
}

#[test]
fn syntax_assets_are_lazy_singletons_and_explicit_modes_select_themes() {
    assert!(std::ptr::eq(syntax_set(), syntax_set()));
    assert!(std::ptr::eq(theme_set(), theme_set()));
    assert!(!std::ptr::eq(
        selected_syntax_theme(palette::PaletteMode::Dark),
        selected_syntax_theme(palette::PaletteMode::Light),
    ));
}

#[test]
fn depth_quantization_cannot_reintroduce_reserved_semantic_colors() {
    let reserved = [
        palette::WHALE_HUMAN,
        palette::WHALE_LIVE,
        palette::WHALE_ACTION,
        palette::WHALE_ERROR,
    ];
    for depth in [
        palette::ColorDepth::TrueColor,
        palette::ColorDepth::Ansi256,
        palette::ColorDepth::Ansi16,
    ] {
        let reserved_at_depth = reserved.map(|color| palette::adapt_color(color, depth));
        for semantic in reserved {
            let Color::Rgb(r, g, b) = semantic else {
                panic!("reserved syntax guard expects RGB semantic colors");
            };
            let syntax = syntax_rgb_to_terminal_color(r, g, b, palette::PaletteMode::Dark, depth);
            assert!(
                !reserved_at_depth.contains(&syntax),
                "{syntax:?} reintroduced a reserved color at {depth:?}"
            );
        }
    }
}

#[test]
fn code_block_indentation_is_preserved_in_render() {
    // Leading whitespace in code blocks is semantic — indented lines must
    // not be stripped to column zero when rendered.
    let md = "```\nfn main() {\n    println!(\"hi\");\n}\n```\n";
    let lines = render_markdown(md, 80, Style::default());
    let text: Vec<String> = lines
        .iter()
        .map(|l| {
            l.spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>()
        })
        .collect();
    // The indented line must start with spaces (the 2-space code prefix
    // plus the 4-space source indentation).
    let indented = text
        .iter()
        .find(|t| t.contains("println"))
        .expect("should find println line");
    assert!(
        indented.starts_with("      "),
        "expected 6+ leading spaces (2 block prefix + 4 indent), got: {indented:?}"
    );
}

#[test]
fn markdown_grapheme_width_uses_tab_stop_and_string_width() {
    // At column 0 a tab fills to column 8.
    assert_eq!(markdown_grapheme_width("\t", 0), 8);
    // At column 4 a tab fills to column 8 (4 remaining).
    assert_eq!(markdown_grapheme_width("\t", 4), 4);
    // At column 8 a tab fills to the next stop at 16 (8 columns).
    assert_eq!(markdown_grapheme_width("\t", 8), 8);
    // Regular ASCII is 1.
    assert_eq!(markdown_grapheme_width("a", 0), 1);
    // A fully-qualified keycap is one two-column grapheme.
    assert_eq!(markdown_grapheme_width("1\u{fe0f}\u{20e3}", 0), 2);
}

#[test]
fn ordered_and_unordered_list_items_parse() {
    let parsed = parse("- alpha\n* beta\n1. gamma\n");
    let items: Vec<_> = parsed
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::ListItem { bullet, text, .. } => Some((bullet.as_str(), text.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(items, vec![("-", "alpha"), ("-", "beta"), ("1.", "gamma")]);
}

#[test]
fn blockquote_lines_parse_with_depth() {
    let parsed = parse("> hello\n>\n>> nested\n> > spaced\n>no-space\n>\t tabbed\nlone > arrow\n");
    let quotes: Vec<_> = parsed
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Quote { depth, text } => Some((*depth, text.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(
        quotes,
        vec![
            (1, "hello"),
            (1, ""),
            (2, "nested"),
            (2, "spaced"),
            (1, "no-space"),
            (1, "tabbed"),
        ]
    );
    // `lone > arrow` starts with prose, so it stays a paragraph.
    assert_eq!(parsed.blocks.len(), 7);
}

#[test]
fn code_fence_contains_quote_lines_untouched() {
    // Fenced-code lines are collected before blockquote classification, so
    // `>` inside a fence must stay literal code content.
    let parsed = parse("```\n> not a quote\n\n> but this is\n```\n");
    let code: Vec<_> = parsed
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Code { line, .. } => Some(line.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(code, vec!["> not a quote", "", "> but this is"]);
    assert!(
        parsed
            .blocks
            .iter()
            .all(|b| !matches!(b, Block::Quote { .. })),
        "lines inside a fence must stay code, never quotes"
    );
}

#[test]
fn four_backtick_fence_keeps_shorter_fence_and_quotes_as_code() {
    // A ```` opener must not be closed by a shorter ``` line: the shorter
    // fence and any `>` lines after it stay code content (CommonMark
    // fence-length rule), and the block only closes on a fence >= opener.
    let parsed = parse("````\n```\n> still code\n`````\n> now a quote\n");
    let code: Vec<_> = parsed
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Code { line, .. } => Some(line.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(code, vec!["```", "> still code"]);
    let quotes: Vec<_> = parsed
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Quote { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(quotes, vec!["now a quote"]);
}

#[test]
fn longer_fence_closes_shorter_opener() {
    // CommonMark: a closing fence may be longer than the opener; only the
    // opener's length is the minimum.
    let parsed = parse("```\ncode\n````\nplain\n");
    let code: Vec<_> = parsed
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Code { line, .. } => Some(line.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(code, vec!["code"]);
    let paragraphs: Vec<_> = parsed
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Paragraph { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(paragraphs, vec!["plain"]);
}

#[test]
fn backticks_with_info_do_not_close_an_open_fence() {
    let parsed = parse("```\n```rust\n> still code\n```\n");
    let code: Vec<_> = parsed
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Code { line, .. } => Some(line.as_str()),
            _ => None,
        })
        .collect();

    assert_eq!(code, vec!["```rust", "> still code"]);
    assert!(
        parsed
            .blocks
            .iter()
            .all(|block| !matches!(block, Block::Quote { .. }))
    );
}

#[test]
fn blockquote_renders_rail_and_inline_formatting() {
    let rendered = render_markdown_tagged(
        "> **bold** `code` and see https://example.com",
        80,
        Style::default(),
    );
    assert_eq!(
        tagged_visible(&rendered),
        vec!["│ bold code and see https://example.com"]
    );
    let spans = &rendered[0].line.spans;
    assert_eq!(spans[0].content, "│ ");
    assert!(
        spans
            .iter()
            .any(|span| span.content == "bold" && span.style.add_modifier.contains(Modifier::BOLD)),
        "inline bold must survive inside a quote"
    );
    assert!(
        spans
            .iter()
            .any(|span| span.content == "code" && span.style.bg == Some(palette::SURFACE_ELEVATED)),
        "inline code is styled distinctly from plain text"
    );
    // First-row rail is stripped by the transcript rail-scan along with
    // the assistant glyph, so copy must report 0 here (mirror list items)
    // — reporting the rail width would strip it twice and lose text.
    assert_eq!(rendered[0].copy_prefix_width, 0);
    assert_eq!(
        rendered[0].links,
        vec![osc8::LineLink {
            col_start: 20,
            col_end: 38,
            target: "https://example.com".to_string(),
            line: None,
        }]
    );
}

#[test]
fn nested_blockquote_renders_multiple_rails_capped() {
    let rendered = render_markdown_tagged(">>> deep\n>>>>>>>>>> too deep\n", 80, Style::default());
    assert_eq!(
        tagged_visible(&rendered),
        vec!["│ │ │ deep", "│ │ │ │ too deep"]
    );
    assert_eq!(
        rendered[0]
            .line
            .spans
            .iter()
            .take(3)
            .map(|span| span.content.as_ref())
            .collect::<Vec<_>>(),
        vec!["│ ", "│ ", "│ "],
        "each rail must remain independently discoverable by selection copy"
    );
}

#[test]
fn blockquote_wraps_with_continuation_rail_indent() {
    let source = "> alpha beta gamma delta epsilon zeta";
    let rendered = render_markdown_tagged(source, 12, Style::default());
    let visible = tagged_visible(&rendered);
    assert!(visible.len() > 1, "fixture must wrap: {visible:?}");
    for row in &visible {
        assert!(
            row.starts_with("│ "),
            "every row starts with the rail: {row:?}"
        );
    }
    for row in &rendered {
        assert_eq!(row.copy_prefix_width, 0);
    }
    for width in rendered.iter().map(|row| {
        row.line
            .spans
            .iter()
            .map(|span| span.content.as_ref().width())
            .sum::<usize>()
    }) {
        assert!(width <= 12, "rendered width {width} exceeds budget");
    }
    // Rows re-join into the quote content (rail and alignment stripped).
    let combined = visible
        .iter()
        .map(|row| row.trim_start_matches('│').trim_start())
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(combined, &source[2..]);
}

fn tagged_visible(lines: &[RenderedMarkdownLine]) -> Vec<String> {
    lines
        .iter()
        .map(|rendered| {
            rendered
                .line
                .spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect()
        })
        .collect()
}

#[test]
fn http_links_keep_visible_text_and_out_of_band_metadata() {
    let source = "see https://example.com for details";
    let rendered = render_markdown_tagged(source, 80, Style::default());
    assert_eq!(tagged_visible(&rendered), vec![source]);
    assert!(
        rendered
            .iter()
            .flat_map(|line| &line.line.spans)
            .all(|span| { !span.content.contains('\x1b') && !span.content.contains("]8;;") }),
        "escape payloads must never enter visible spans"
    );
    assert_eq!(
        rendered[0].links,
        vec![osc8::LineLink {
            col_start: 4,
            col_end: 22,
            target: "https://example.com".to_string(),
            line: None,
        }]
    );
}

#[test]
fn bare_http_links_exclude_surrounding_punctuation_from_target() {
    let source = "see (https://example.com/path).";
    let rendered = render_markdown_tagged(source, 80, Style::default());
    assert_eq!(tagged_visible(&rendered), vec![source]);
    assert_eq!(rendered[0].links.len(), 1);
    let link = &rendered[0].links[0];
    assert_eq!(link.target, "https://example.com/path");
    assert_eq!(link.col_start, 5);
    assert_eq!(link.col_end, 28);
}

#[test]
fn bare_http_links_preserve_balanced_parentheses_in_target() {
    let url = "https://en.wikipedia.org/wiki/Function_(mathematics)";
    let source = format!("see {url}.");
    let rendered = render_markdown_tagged(&source, 100, Style::default());
    assert_eq!(tagged_visible(&rendered), vec![source]);
    assert_eq!(rendered[0].links.len(), 1);
    assert_eq!(rendered[0].links[0].target, url);
}

#[test]
fn wrapped_url_chunks_keep_visible_label_and_full_target() {
    let url = "https://raw.githubusercontent.com/Hmbown/deepseek-skills/main/index.json";
    let rendered = render_markdown_tagged(url, 34, Style::default());
    let visible = tagged_visible(&rendered);
    assert!(visible.len() > 1, "fixture must wrap: {visible:?}");
    assert_eq!(visible.concat(), url);
    for (line, text) in rendered.iter().zip(&visible) {
        assert_eq!(line.links.len(), 1, "each wrapped chunk is linked");
        assert_eq!(line.links[0].target, url);
        assert_eq!(line.links[0].col_start, 0);
        assert_eq!(line.links[0].col_end, text.width().saturating_sub(1));
        assert!(!text.contains('\x1b') && !text.contains("]8;;"));
    }
}

#[test]
fn named_link_shows_only_label_and_keeps_target_in_metadata() {
    let rendered = render_markdown_tagged(
        "read [the docs](https://example.com/guide) now",
        80,
        Style::default(),
    );
    assert_eq!(tagged_visible(&rendered), vec!["read the docs now"]);
    assert_eq!(
        rendered[0].links,
        vec![osc8::LineLink {
            col_start: 5,
            col_end: 12,
            target: "https://example.com/guide".to_string(),
            line: None,
        }]
    );
}

#[test]
fn named_links_keep_angle_bracketed_destinations() {
    let wiki = "https://en.wikipedia.org/wiki/Function_(mathematics)";
    let bracketed = format!("[link](<{wiki}>)");
    let padded = format!("[link]( <{wiki}> )");
    for (markup, target) in [
        (bracketed.as_str(), Some(wiki)),
        (padded.as_str(), Some(wiki)),
        (
            r"[link](<https://example.com/a\>)b>)",
            Some("https://example.com/a>)b"),
        ),
        (
            r"[link](<https://example.com/a\<b?x=1&amp;y=2\&copy;>)",
            Some("https://example.com/a<b?x=1&y=2&copy;"),
        ),
        (r"[link](<https://example.com/a\>)", None),
        (r#"[link](<https://example.com/a> "title")"#, None),
        (
            "![link](<https://example.com/image.png>)",
            Some("https://example.com/image.png"),
        ),
        (
            "[![link](<https://example.com/image.png>)](https://example.com/docs)",
            Some("https://example.com/docs"),
        ),
        (
            "[![link](https://example.com/image.png)](<https://example.com/docs>)",
            Some("https://example.com/docs"),
        ),
    ] {
        let rendered = render_markdown_tagged(&format!("read {markup} now"), 80, Style::default());
        assert_eq!(tagged_visible(&rendered), vec!["read link now"], "{markup}");
        let links: Vec<_> = target
            .map(|target| osc8::LineLink {
                col_start: 5,
                col_end: 8,
                target: target.to_string(),
                line: None,
            })
            .into_iter()
            .collect();
        assert_eq!(rendered[0].links, links, "{markup}");
    }
}

#[test]
fn named_links_reject_non_web_schemes_and_normalize_http_scheme() {
    let unsafe_link = render_markdown_tagged("[run](javascript:alert)", 80, Style::default());
    assert_eq!(tagged_visible(&unsafe_link), vec!["run"]);
    assert!(unsafe_link.iter().all(|line| line.links.is_empty()));

    let web_link =
        render_markdown_tagged("[docs](HTTPS://example.com/guide)", 80, Style::default());
    assert_eq!(tagged_visible(&web_link), vec!["docs"]);
    assert_eq!(web_link[0].links[0].target, "https://example.com/guide");
}

#[test]
fn named_links_target_absolute_paths_with_the_file_scheme() {
    let rendered = render_markdown_tagged(
        "edit [main.rs](/repo/src/main.rs) now",
        80,
        Style::default(),
    );
    assert_eq!(tagged_visible(&rendered), vec!["edit main.rs now"]);
    assert_eq!(
        rendered[0].links,
        vec![osc8::LineLink {
            col_start: 5,
            col_end: 11,
            target: "file:///repo/src/main.rs".to_string(),
            line: None,
        }]
    );

    let explicit =
        render_markdown_tagged("[main.rs](FILE:///repo/src/main.rs)", 80, Style::default());
    assert_eq!(explicit[0].links[0].target, "file:///repo/src/main.rs");
}

#[test]
fn resolver_links_inline_code_paths_dirs_urls_and_relative_markdown_links() {
    let mut resolver = |candidate: &str| match candidate {
        "src/main.rs:42" => Some(ResolvedLink {
            target: "file:///repo/src/main.rs".to_string(),
            line: Some(42),
        }),
        "dynamis/build/support-final/" => Some(ResolvedLink {
            target: "file:///repo/dynamis/build/support-final".to_string(),
            line: None,
        }),
        "docs/guide.md#L7" => Some(ResolvedLink {
            target: "file:///repo/docs/guide.md".to_string(),
            line: Some(7),
        }),
        _ => None,
    };
    let rendered = render_markdown_tagged_with_palette_and_links(
        "check `src/main.rs:42` and `dynamis/build/support-final/` and `https://example.com` and [guide](docs/guide.md#L7) plus src/main.rs",
        200,
        Style::default(),
        palette::PaletteMode::Dark,
        Some(&mut resolver),
    );
    assert_eq!(rendered[0].links.len(), 4);
    assert_eq!(rendered[0].links[0].target, "file:///repo/src/main.rs");
    assert_eq!(rendered[0].links[0].line, Some(42));
    assert_eq!(
        rendered[0].links[1].target,
        "file:///repo/dynamis/build/support-final"
    );
    assert_eq!(rendered[0].links[1].line, None);
    assert_eq!(rendered[0].links[2].target, "https://example.com");
    assert_eq!(rendered[0].links[2].line, None);
    assert_eq!(rendered[0].links[3].target, "file:///repo/docs/guide.md");
    assert_eq!(rendered[0].links[3].line, Some(7));
}

#[test]
fn classify_inline_code_accepts_urls_and_paths_and_rejects_code_globs_and_unc() {
    assert_eq!(
        classify_inline_code("https://example.com/docs"),
        Some(InlineCodeKind::Url)
    );
    assert_eq!(
        classify_inline_code("http://localhost:8080"),
        Some(InlineCodeKind::Url)
    );
    assert_eq!(
        classify_inline_code("src/main.rs:42"),
        Some(InlineCodeKind::Path)
    );
    assert_eq!(
        classify_inline_code("dynamis/build/support-final/"),
        Some(InlineCodeKind::Path)
    );
    assert_eq!(classify_inline_code("Makefile"), Some(InlineCodeKind::Path));
    assert_eq!(
        classify_inline_code("Dockerfile"),
        Some(InlineCodeKind::Path)
    );

    for rejected in [
        "",
        "src/a.rs src/b.rs",
        "ftp://example.com/file",
        "javascript:alert(1)",
        "src/*.rs",
        "a=b.c",
        "foo<T>",
        "a|b",
        "a;b",
        "//server/share/file.txt",
        "\\\\server\\share\\file.txt",
        "1.2.3",
        "justword",
    ] {
        assert_eq!(classify_inline_code(rejected), None, "{rejected:?}");
    }
}

#[test]
fn inline_code_path_with_no_resolver_stays_plain_code() {
    let rendered = render_markdown_tagged("see `src/main.rs:42`", 80, Style::default());
    assert!(rendered[0].links.is_empty());
}

#[test]
fn named_links_reject_relative_paths_and_smuggled_control_bytes() {
    // Nothing here resolves a relative path against a workspace root, so a
    // relative destination would link to whatever the terminal's cwd is.
    let relative = render_markdown_tagged("[main.rs](src/main.rs)", 80, Style::default());
    assert_eq!(tagged_visible(&relative), vec!["main.rs"]);
    assert!(relative.iter().all(|line| line.links.is_empty()));

    let hostile = render_markdown_tagged(
        "[log](/tmp/a\x07b\x1b]8;;https://evil.test\x1b\\c)",
        80,
        Style::default(),
    );
    assert!(
        hostile.iter().all(|line| line.links.is_empty()),
        "control bytes must not reach a link target: {hostile:?}"
    );

    // A `file://host/share` destination is a remote reference, not a local
    // path, and must not be rewritten into one.
    let host = render_markdown_tagged("[share](file://evil.test/etc)", 80, Style::default());
    assert!(host.iter().all(|line| line.links.is_empty()));
}

#[test]
fn bare_paths_in_prose_are_never_linkified() {
    let rendered = render_markdown_tagged(
        "the fix landed in /repo/src/main.rs today",
        80,
        Style::default(),
    );
    assert!(rendered.iter().all(|line| line.links.is_empty()));
}

#[test]
fn table_separator_row_is_kept() {
    // Separator rows are now kept as TableSeparator blocks so the
    // renderer can draw horizontal rules at the correct positions.
    let src = "| 项目属性 | 详情 |\n|----------|------|\n| **语言** | Rust 1.88+ |\n";
    let parsed = parse(src);
    let blocks: Vec<_> = parsed.blocks.iter().collect();
    // Should have 2 TableRow blocks (header + data) + 1 TableSeparator
    let table_rows: Vec<_> = blocks
        .iter()
        .filter(|b| matches!(b, Block::TableRow(_)))
        .collect();
    assert_eq!(table_rows.len(), 2, "expected 2 table rows: {blocks:?}");
    let separators: Vec<_> = blocks
        .iter()
        .filter(|b| matches!(b, Block::TableSeparator))
        .collect();
    assert_eq!(
        separators.len(),
        1,
        "expected 1 table separator: {blocks:?}"
    );
}

#[test]
fn bold_markers_stripped_in_render() {
    let src = "这是一个 **Rust 工作区项目**，包含多个 crate。\n";
    let lines = render_markdown(src, 80, Style::default());
    let text: String = lines
        .iter()
        .flat_map(|l| l.spans.iter().map(|s| s.content.as_ref()))
        .collect();
    assert!(
        !text.contains("**"),
        "bold markers leaked into output: {text:?}"
    );
    assert!(text.contains("Rust"), "bold content missing: {text:?}");
}

#[test]
fn table_renders_with_box_drawing_borders() {
    let src = "| 文件 | 改动 |\n|---|---|\n| foo.rs | 重写 |\n";
    let lines = render_markdown(src, 60, Style::default());
    let text: String = lines
        .iter()
        .flat_map(|l| l.spans.iter().map(|s| s.content.as_ref()))
        .collect();
    // Column pipes still present
    assert!(text.contains('│'), "table pipe separator missing: {text:?}");
    // Separator row rendered as middle border, not raw markdown
    assert!(
        !text.contains("|---|"),
        "raw separator row leaked: {text:?}"
    );
    // Top and bottom borders present
    assert!(
        text.contains('\u{250C}'),
        "top-left corner missing: {text:?}"
    );
    assert!(
        text.contains('\u{2510}'),
        "top-right corner missing: {text:?}"
    );
    assert!(
        text.contains('\u{2514}'),
        "bottom-left corner missing: {text:?}"
    );
    assert!(
        text.contains('\u{2518}'),
        "bottom-right corner missing: {text:?}"
    );
    // Middle separator present (at the |---|---| position)
    assert!(
        text.contains('\u{251C}'),
        "middle-left junction missing: {text:?}"
    );
    assert!(
        text.contains('\u{2524}'),
        "middle-right junction missing: {text:?}"
    );
}

#[test]
fn table_pipes_inside_inline_code_stay_in_the_cell() {
    let src = "| Check | Result |\n\
               |---|---|\n\
               | `strings ~/.cargo/bin/codewhale-tui | grep -c \"legacy marker\"` | 0 matches |\n";
    let parsed = parse(src);

    let rows: Vec<&Vec<String>> = parsed
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::TableRow(cells) => Some(cells),
            _ => None,
        })
        .collect();

    assert_eq!(rows.len(), 2, "expected header + data row: {rows:?}");
    assert_eq!(
        rows[1],
        &vec![
            "`strings ~/.cargo/bin/codewhale-tui | grep -c \"legacy marker\"`".to_string(),
            "0 matches".to_string(),
        ]
    );

    let rendered_lines = visible_lines(&render_markdown(src, 200, Style::default()));
    let rendered = rendered_lines.join("\n");
    assert!(
        rendered.contains("grep -c"),
        "inline-code command was lost: {rendered}"
    );
    let data_line = rendered_lines
        .iter()
        .find(|line| line.contains("strings ~/.cargo/bin/codewhale-tui"))
        .expect("data row should render");
    assert_eq!(
        data_line.matches('│').count(),
        3,
        "two-column table row should have left, middle, and right separators: {data_line:?}"
    );
}

/// Cells longer than the per-column width must word-wrap to multiple
/// lines instead of getting truncated with `…`. Truncation silently
/// drops content the user can never see — particularly bad in narrow
/// Windows terminals or with verbose English/Chinese instructional
/// tables (the common LLM-output case).
#[test]
fn table_cell_wider_than_column_wraps_instead_of_truncating() {
    let src = "| Feature | How to verify |\n\
               |---|---|\n\
               | Workspace-local commands | Drop a .deepseek/commands/foo.md in any project, run deepseek from there, type /foo — should dispatch |\n";
    let lines = render_markdown(src, 80, Style::default());
    let combined: String = lines
        .iter()
        .flat_map(|l| l.spans.iter().map(|s| s.content.as_ref()))
        .collect();

    assert!(
        !combined.contains('…'),
        "table cell was truncated with `…` instead of wrapping; got: {combined:?}"
    );
    assert!(
        combined.contains("type /foo"),
        "tail of long cell was lost; got: {combined:?}"
    );
    assert!(
        combined.contains("Workspace-local commands"),
        "short cell content lost; got: {combined:?}"
    );
}

/// Wrapped table rows must keep column separators on every visual
/// line so the columns remain visually aligned across all wrapped
/// segments. A wrapped row's continuation lines should still show
/// the `│` separator pipes at the same column positions.
#[test]
fn wrapped_table_row_preserves_column_separators() {
    let src = "| A | B |\n\
               |---|---|\n\
               | short | this is a very very long second cell that absolutely must wrap to a new visual line because it cannot fit in the column allocated to it at this terminal width |\n";
    let lines = render_markdown(src, 60, Style::default());
    let rendered: Vec<String> = lines
        .iter()
        .map(|l| {
            l.spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>()
        })
        .collect();

    // Every line in the rendered table — including wrapped continuation
    // lines — must show the pipe column separator. We identify table
    // body lines as ones that start with the row separator `│`.
    let body_lines: Vec<&String> = rendered.iter().filter(|s| s.starts_with('│')).collect();

    assert!(
        body_lines.len() >= 3,
        "expected at least header + multi-line data row (3+ body lines), got {}: {:?}",
        body_lines.len(),
        body_lines
    );

    for line in &body_lines {
        assert!(
            line.matches('│').count() >= 3,
            "every wrapped table line should have N+1 column separators \
             for N columns; got fewer in: {line:?}"
        );
    }

    // All of the long cell's content must appear across the wrapped lines.
    let combined: String = rendered.join("\n");
    for fragment in ["this is a very very long", "must wrap", "terminal width"] {
        assert!(
            combined.contains(fragment),
            "fragment {fragment:?} missing from wrapped output:\n{combined}"
        );
    }
    let target = "https://example.com/guide";
    let label = "y".repeat(120);
    let table = format!("| A | B |\n|---|---|\n| 界 | [{label}]({target}) |");
    let rows = render_markdown_tagged(&table, 36, Style::default());
    let mut linked_width = 0;
    for row in rows.iter().filter(|row| !row.links.is_empty()) {
        let visible = row.line.to_string();
        let start = visible.find('y').unwrap();
        assert_eq!(row.links.len(), 1);
        let link = &row.links[0];
        assert_eq!(link.target, target);
        assert_eq!(link.col_start, visible[..start].width());
        let width = link.col_end - link.col_start + 1;
        assert_eq!(width, visible.matches('y').count());
        assert!(link.col_end < row.line.width());
        linked_width += width;
    }
    assert_eq!(linked_width, label.len());
}

// ─── Paragraph wrap regression suite (#1344, #1351) ────────────────────
//
// The bug: paragraph wrap (render_line_with_links) is word-based. A
// single word wider than the available width was placed alone on a line
// and silently overflowed the right edge of the transcript. Long URLs /
// paths / hashes / no-whitespace CJK runs all hit this. The fix
// hard-breaks overlong words at grapheme boundaries; these tests pin
// that across widths 40/60/80/120.

fn rendered_widths(rendered: &[Line<'static>]) -> Vec<usize> {
    rendered
        .iter()
        .map(|l| {
            l.spans
                .iter()
                .map(|s| s.content.as_ref().width())
                .sum::<usize>()
        })
        .collect()
}

fn render_paragraph_for_test(text: &str, width: usize) -> Vec<Line<'static>> {
    render_line_with_links(text, width, Style::default(), Style::default())
}

#[test]
fn paragraph_wrap_breaks_overlong_word_at_width_40() {
    // 200-char no-whitespace token must not exceed the 40-col window.
    let long = "a".repeat(200);
    let rendered = render_paragraph_for_test(&long, 40);
    for w in rendered_widths(&rendered) {
        assert!(w <= 40, "rendered width {w} exceeds 40-col window");
    }
    // And the full content must still be present across the wrapped lines.
    let combined: String = rendered
        .iter()
        .flat_map(|l| l.spans.iter().map(|s| s.content.to_string()))
        .collect();
    assert_eq!(combined.matches('a').count(), 200);
}

#[test]
fn paragraph_wrap_breaks_no_whitespace_cjk_at_width_40() {
    // #963: long CJK runs without whitespace must wrap by display width
    // instead of overflowing or truncating. Each Han character is 2 cols.
    let long = "界".repeat(300);
    let rendered = render_paragraph_for_test(&long, 40);
    for w in rendered_widths(&rendered) {
        assert!(w <= 40, "rendered width {w} exceeds 40-col window");
    }
    let combined: String = rendered
        .iter()
        .flat_map(|l| l.spans.iter().map(|s| s.content.to_string()))
        .collect();
    assert_eq!(combined.chars().filter(|&ch| ch == '界').count(), 300);
    assert!(
        rendered.len() >= 15,
        "300 double-width chars should wrap into many rows, got {}",
        rendered.len()
    );
}

#[test]
fn paragraph_wrap_breaks_overlong_word_at_widths_60_80_120() {
    let long = format!("https://example.com/{}", "p".repeat(180));
    for &width in &[60usize, 80, 120] {
        let rendered = render_paragraph_for_test(&long, width);
        for w in rendered_widths(&rendered) {
            assert!(
                w <= width,
                "width={width}: rendered line width {w} exceeds budget"
            );
        }
        assert!(rendered.len() >= 2, "width={width}: expected wrap");
    }
}

#[test]
fn paragraph_wrap_keeps_short_words_unbroken() {
    // Regression guard: short words must still be broken at whitespace,
    // not mid-word. Width 40, only short words, expect zero mid-word
    // breaks (each line reads as natural English).
    let text = "the quick brown fox jumps over the lazy dog and then it stops moving";
    let rendered = render_paragraph_for_test(text, 40);
    for line in &rendered {
        let s: String = line.spans.iter().map(|s| s.content.to_string()).collect();
        // Heuristic: trimmed line should not start with a partial word
        // (i.e. should start with a real English start) — every line in
        // this fixture starts with a word in our short list.
        let first = s.split_whitespace().next().unwrap_or("");
        assert!(
            [
                "the", "quick", "brown", "fox", "jumps", "over", "lazy", "dog", "and", "then",
                "it", "stops", "moving"
            ]
            .contains(&first),
            "line {s:?} appears to start with a partial word"
        );
    }
}

#[test]
fn paragraph_wrap_mixed_short_and_overlong_word() {
    // The overlong word must wrap; the trailing short words must pack
    // onto subsequent lines. The combined content is preserved.
    let long = "x".repeat(150);
    let text = format!("intro {long} tail words go here");
    let rendered = render_paragraph_for_test(&text, 80);
    for w in rendered_widths(&rendered) {
        assert!(w <= 80, "rendered width {w} exceeds 80-col window");
    }
    let combined: String = rendered
        .iter()
        .flat_map(|l| l.spans.iter().map(|s| s.content.to_string()))
        .collect();
    for fragment in ["intro", "tail", "words", "go", "here"] {
        assert!(
            combined.contains(fragment),
            "fragment {fragment:?} missing from wrapped output:\n{combined}"
        );
    }
    assert_eq!(combined.matches('x').count(), 150);
}

#[test]
fn paragraph_wrap_handles_zero_width_gracefully() {
    // Width 0 should not panic or hang; it returns the input as-is or
    // empty, but never produces a line wider than 0 (when 0 means "no
    // budget at all"). This pins the early-return path against future
    // regressions.
    let rendered = render_paragraph_for_test("hello world", 0);
    // Any output is acceptable (the path is degenerate); assert no panic.
    let _ = rendered;
}

fn rendered_text(rendered: &[Line<'static>]) -> String {
    rendered
        .iter()
        .flat_map(|l| l.spans.iter().map(|s| s.content.as_ref()))
        .collect()
}

fn assert_rendered_widths_fit(rendered: &[Line<'static>], width: usize, label: &str) {
    for line_width in rendered_widths(rendered) {
        assert!(
            line_width <= width,
            "{label} width={width}: rendered line width {line_width} exceeds budget"
        );
    }
}

// ── Unicode / CJK / emoji / combining-char width QA (#3488) ────────────

#[test]
fn paragraph_wrap_keeps_unicode_runs_within_qa_widths() {
    let cases = [
        ("cjk", "界".repeat(300)),
        ("emoji", "😀".repeat(200)),
        ("mixed-cjk-emoji", "界😀世🚀".repeat(90)),
    ];

    for (label, text) in cases {
        for &width in &[80usize, 100, 120] {
            let rendered = render_paragraph_for_test(&text, width);
            assert_rendered_widths_fit(&rendered, width, label);
            assert_eq!(
                rendered_text(&rendered),
                text,
                "{label} width={width}: content changed while wrapping"
            );

            let min_lines = text.width().div_ceil(width);
            assert!(
                rendered.len() >= min_lines,
                "{label} width={width}: expected at least {min_lines} lines, got {}",
                rendered.len()
            );
        }
    }
}

#[test]
fn paragraph_wrap_preserves_mixed_unicode_and_ascii_fragments() {
    let cjk = "这是一个测试字符串".repeat(10); // 80 Han chars = 160 cols
    let emoji = "🚀".repeat(12);
    let text = format!("Note: {cjk} done {emoji}");

    for &width in &[80usize, 100, 120] {
        let rendered = render_paragraph_for_test(&text, width);
        assert_rendered_widths_fit(&rendered, width, "mixed unicode/ascii");

        let visible = visible_lines(&rendered).join("\n");
        for fragment in ["Note:", "测试", "done"] {
            assert!(
                visible.contains(fragment),
                "width={width}: fragment {fragment:?} missing from output:\n{visible}"
            );
        }
        assert_eq!(
            visible.matches('🚀').count(),
            12,
            "width={width}: emoji content lost"
        );
    }
}

#[test]
fn narrow_table_stacks_rows_as_header_value_lines() {
    let target = "https://example.com/x";
    let src = format!("| Key | Link |\n|---|---|\n| a | [go]({target}) |\n| b | longer value |\n");
    let rows = render_markdown_tagged(&src, 8, Style::default());
    let text: Vec<String> = rows.iter().map(|row| row.line.to_string()).collect();
    for row in &rows {
        assert!(row.line.width() <= 8, "row overflows width 8: {text:?}");
    }
    assert!(
        !text.concat().contains('│'),
        "narrow table kept columns: {text:?}"
    );
    assert_eq!(text[0], "Key: a");
    let link_row = rows.iter().find(|row| !row.links.is_empty()).unwrap();
    assert_eq!(link_row.links[0].target, target);
    assert!(text.contains(&"Key: b".to_string()), "{text:?}");
}

#[test]
fn table_render_keeps_cjk_cells_within_qa_widths() {
    let cjk = "界".repeat(80);
    let src = format!("| Name | Value |\n|---|---|\n| CJK | {cjk} |\n");

    for &width in &[80usize, 100, 120] {
        let rendered = render_markdown(&src, width as u16, Style::default());
        assert_rendered_widths_fit(&rendered, width, "table cjk");
        assert_eq!(
            rendered_text(&rendered).matches('界').count(),
            80,
            "width={width}: CJK table cell content lost"
        );
    }
}

#[test]
fn paragraph_wrap_keeps_cjk_transcript_within_narrow_widths() {
    // The seed cases cover 80/100/120; narrow terminals (resize / small
    // panes) are the other half of #3488's terminal-width lane. A CJK
    // transcript paragraph must still wrap inside tiny windows without
    // overflowing the border or dropping content.
    let text = "实时输出结果显示正常".repeat(6); // 60 Han glyphs, 120 cols
    for &width in &[20usize, 40] {
        let rendered = render_paragraph_for_test(&text, width);
        assert_rendered_widths_fit(&rendered, width, "narrow cjk transcript");
        assert_eq!(
            rendered_text(&rendered),
            text,
            "width={width}: CJK transcript content changed while wrapping"
        );
    }
}

// A deliberate measurement probe, not an assertion: run it with
// `--nocapture` to read the per-append cost. Printing is the whole point,
// so the module-wide stdout ban is lifted here the same way
// `core/engine/tests.rs` lifts it for its probes.
#[allow(clippy::print_stdout)]
#[test]
fn probe_incremental_stream_cost() {
    // Faithful to one streaming message: the document grows a word at a
    // time and the render path re-parses and re-renders the whole visible
    // text on every tick. Reports the cost per 250 appends so growth with
    // message size is visible.
    use std::time::Instant;
    let words: Vec<&str> =
        "the quick brown fox jumps over a lazy dog and then keeps going for a while"
            .split(' ')
            .collect();
    let mut doc = String::new();
    let width = 100u16;
    let mut window_start = Instant::now();
    for i in 0..2000usize {
        doc.push_str(words[i % words.len()]);
        doc.push(' ');
        let parsed = parse(&doc);
        let lines = render_parsed(&parsed, width, Style::default());
        std::hint::black_box(&lines);
        if (i + 1) % 250 == 0 {
            let elapsed = window_start.elapsed();
            println!(
                "PROBE bytes={} per_append={:?} total={:?}",
                doc.len(),
                elapsed / 250,
                elapsed
            );
            window_start = Instant::now();
        }
    }
}
