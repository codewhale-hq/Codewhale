//! REPL fence-extraction utilities.
//!
//! The agent's main loop scans assistant text for ` ```repl ` fenced blocks
//! and feeds them to a [`crate::runtime::PythonRuntime`]. Capturing
//! `FINAL(...)` and routing sub-LLM RPCs are handled inside the runtime via
//! a stdin/stdout protocol — no scraping required here.

const REPL_FENCE: &str = "```repl";
const MIN_CLOSING_TICKS: usize = 3;

struct OpeningFence {
    start: usize,
    body_start: usize,
}

struct ClosingFence {
    line_start: usize,
    fence_end: usize,
    next_line_start: usize,
}

fn is_horizontal_whitespace(b: u8) -> bool {
    b == b' ' || b == b'\t'
}

/// First opening `` ```repl `` fence at or after `from`.
///
/// A fence must open its own line (up to three spaces of indent, as in
/// Markdown) and carry no other info string. Prose that mentions the fence
/// mid-line, or a `` ```repl-output `` block, is not code to execute.
fn next_repl_fence(text: &str, from: usize) -> Option<OpeningFence> {
    if from >= text.len() {
        return None;
    }
    let mut line_start = if from == 0 || text.as_bytes().get(from - 1) == Some(&b'\n') {
        from
    } else {
        from + text[from..].find('\n')? + 1
    };
    while line_start < text.len() {
        let line_end = text[line_start..]
            .find('\n')
            .map_or(text.len(), |offset| line_start + offset);
        let line = &text[line_start..line_end];
        let next_line_start = if line_end < text.len() {
            line_end + 1
        } else {
            text.len()
        };
        let indent = line.len() - line.trim_start_matches(' ').len();
        if indent <= 3
            && line[indent..]
                .strip_prefix(REPL_FENCE)
                .is_some_and(|info| info.trim().is_empty())
        {
            return Some(OpeningFence {
                start: line_start + indent,
                body_start: next_line_start,
            });
        }
        if line_end >= text.len() {
            return None;
        }
        line_start = next_line_start;
    }
    None
}

/// First line-anchored closing fence at or after `from` (a line start).
///
/// Matches Markdown closing fence rules: 0..=3 leading ASCII spaces, at least
/// 3 backticks, and only optional horizontal whitespace (`' '` / `'\t'`) to
/// EOL (`\r?\n` or EOF).
fn find_closing_fence(text: &str, from: usize) -> Option<ClosingFence> {
    let mut line_start = from;
    while line_start < text.len() {
        let line_end = text[line_start..]
            .find('\n')
            .map_or(text.len(), |offset| line_start + offset);
        let raw_line = &text[line_start..line_end];
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let indent = line.len() - line.trim_start_matches(' ').len();
        if indent <= 3 {
            let after_indent = &line[indent..];
            let ticks = after_indent.bytes().take_while(|&b| b == b'`').count();
            if ticks >= MIN_CLOSING_TICKS
                && after_indent[ticks..].bytes().all(is_horizontal_whitespace)
            {
                let next_line_start = if line_end < text.len() {
                    line_end + 1
                } else {
                    text.len()
                };
                return Some(ClosingFence {
                    line_start,
                    fence_end: line_start + indent + ticks,
                    next_line_start,
                });
            }
        }
        if line_end >= text.len() {
            return None;
        }
        line_start = line_end + 1;
    }
    None
}

/// Check if a string contains a `` ```repl `` fence that opens its own line.
pub fn has_repl_block(text: &str) -> bool {
    next_repl_fence(text, 0).is_some()
}

/// Extract every line-anchored `` ```repl `` block from `text` with byte offsets.
pub fn extract_repl_blocks(text: &str) -> Vec<ReplBlock> {
    let mut blocks = Vec::new();
    let mut search_from = 0;

    while let Some(open) = next_repl_fence(text, search_from) {
        let Some(close) = find_closing_fence(text, open.body_start) else {
            break;
        };
        let raw_code = &text[open.body_start..close.line_start];
        let code = raw_code
            .strip_suffix('\n')
            .map_or(raw_code, |s| s.strip_suffix('\r').unwrap_or(s));
        blocks.push(ReplBlock {
            code: code.to_string(),
            start_offset: open.start,
            end_offset: close.fence_end,
        });
        search_from = close.next_line_start;
    }

    blocks
}

/// A `` ```repl `` code block with byte-offset position info.
#[derive(Debug, Clone)]
pub struct ReplBlock {
    pub code: String,
    /// Byte offset of the first opening backtick (excluding up to 3 spaces of
    /// opening-line indentation).
    pub start_offset: usize,
    /// Exclusive byte offset immediately after the last closing backtick
    /// (excluding trailing horizontal whitespace and line endings).
    pub end_offset: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_repl_block_detects_fence() {
        assert!(has_repl_block("some text\n```repl\ncode\n``` more"));
        assert!(has_repl_block("  ```repl  \r\ncode\n```"));
        assert!(!has_repl_block("no repl here ```python\ncode\n```"));
        assert!(!has_repl_block("just text"));
    }

    #[test]
    fn extract_repl_blocks_single() {
        let text = "before\n```repl\nprint('hello')\n```\nafter";
        let blocks = extract_repl_blocks(text);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].code, "print('hello')");
        assert_eq!(
            &text[blocks[0].start_offset..blocks[0].end_offset],
            "```repl\nprint('hello')\n```"
        );
    }

    #[test]
    fn extract_repl_blocks_multiple() {
        let text = "```repl\ncode1\n```\nmid\n```repl\ncode2\n```\nend";
        let blocks = extract_repl_blocks(text);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].code, "code1");
        assert_eq!(
            &text[blocks[0].start_offset..blocks[0].end_offset],
            "```repl\ncode1\n```"
        );
        assert_eq!(blocks[1].code, "code2");
        assert_eq!(
            &text[blocks[1].start_offset..blocks[1].end_offset],
            "```repl\ncode2\n```"
        );
    }

    #[test]
    fn extract_repl_blocks_empty_when_none() {
        let blocks = extract_repl_blocks("no blocks here");
        assert!(blocks.is_empty());
    }

    #[test]
    fn mid_line_mention_is_not_a_fence() {
        let text = "a ```repl mention\n```\nx\n```";
        assert!(!has_repl_block(text));
        assert!(extract_repl_blocks(text).is_empty());
        assert!(!has_repl_block("```repl-output\nx\n```"));
        assert!(!has_repl_block("    ```repl\nindented code block\n```"));
    }

    #[test]
    fn mid_line_mention_does_not_hide_a_later_fence() {
        let text = "see ```repl here\n```repl\nprint(1)\n```";
        let blocks = extract_repl_blocks(text);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].code, "print(1)");
        assert_eq!(
            &text[blocks[0].start_offset..blocks[0].end_offset],
            "```repl\nprint(1)\n```"
        );
    }

    #[test]
    fn indented_closing_fences_up_to_three_spaces_close_block() {
        for spaces in [" ", "  ", "   "] {
            let text = format!("before\n{spaces}```repl\nprint('ok')\n{spaces}```\nafter");
            assert!(has_repl_block(&text));
            let blocks = extract_repl_blocks(&text);
            assert_eq!(blocks.len(), 1, "expected 1 block for indent {spaces:?}");
            assert_eq!(blocks[0].code, "print('ok')");
            assert_eq!(
                &text[blocks[0].start_offset..blocks[0].end_offset],
                format!("```repl\nprint('ok')\n{spaces}```")
            );
        }
    }

    #[test]
    fn four_space_or_tab_indented_backticks_do_not_close_block() {
        let text = "```repl\n    ```\n\t```\nprint('still inside')\n   ```\nafter";
        let blocks = extract_repl_blocks(text);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].code, "    ```\n\t```\nprint('still inside')");
        assert_eq!(
            &text[blocks[0].start_offset..blocks[0].end_offset],
            "```repl\n    ```\n\t```\nprint('still inside')\n   ```"
        );
    }

    #[test]
    fn nested_labeled_fence_in_python_string_does_not_prematurely_close() {
        let text = "```repl\ns = \"\"\"\n```json\n{\"a\": 1}\n\"\"\"\nprint(s)\n```\nafter";
        let blocks = extract_repl_blocks(text);
        assert_eq!(blocks.len(), 1);
        assert_eq!(
            blocks[0].code,
            "s = \"\"\"\n```json\n{\"a\": 1}\n\"\"\"\nprint(s)"
        );
        assert_eq!(
            &text[blocks[0].start_offset..blocks[0].end_offset],
            "```repl\ns = \"\"\"\n```json\n{\"a\": 1}\n\"\"\"\nprint(s)\n```"
        );
    }

    #[test]
    fn closing_fence_with_trailing_prose_does_not_close_block() {
        let unclosed = "some text\n```repl\ncode\n``` more";
        assert!(has_repl_block(unclosed));
        assert!(extract_repl_blocks(unclosed).is_empty());

        let closed_later = "```repl\ncode\n``` more\n```";
        let blocks = extract_repl_blocks(closed_later);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].code, "code\n``` more");
        assert_eq!(
            &closed_later[blocks[0].start_offset..blocks[0].end_offset],
            closed_later
        );
    }

    #[test]
    fn crlf_and_trailing_horizontal_whitespace_on_fences() {
        let text = "  ```repl  \t\r\nprint('a')\r\nprint('b')\r\n  ```  \t\r\n```repl\r\nprint('c')\r\n```";
        let blocks = extract_repl_blocks(text);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].code, "print('a')\r\nprint('b')");
        assert_eq!(
            &text[blocks[0].start_offset..blocks[0].end_offset],
            "```repl  \t\r\nprint('a')\r\nprint('b')\r\n  ```"
        );
        assert_eq!(blocks[1].code, "print('c')");
        assert_eq!(
            &text[blocks[1].start_offset..blocks[1].end_offset],
            "```repl\r\nprint('c')\r\n```"
        );
    }

    #[test]
    fn longer_closing_backtick_fence_is_included_in_end_offset() {
        let longer_close = "```repl\nx = 1\n````\n```repl\ny = 2\n```";
        let blocks = extract_repl_blocks(longer_close);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].code, "x = 1");
        assert_eq!(
            &longer_close[blocks[0].start_offset..blocks[0].end_offset],
            "```repl\nx = 1\n````"
        );
        assert_eq!(blocks[1].code, "y = 2");
        assert_eq!(
            &longer_close[blocks[1].start_offset..blocks[1].end_offset],
            "```repl\ny = 2\n```"
        );
    }

    #[test]
    fn empty_block_and_unclosed_opening_at_eof() {
        let empty = "```repl\n```";
        let blocks = extract_repl_blocks(empty);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].code, "");
        assert_eq!(&empty[blocks[0].start_offset..blocks[0].end_offset], empty);

        assert!(extract_repl_blocks("```repl").is_empty());
        assert!(extract_repl_blocks("```repl\n").is_empty());
    }

    #[test]
    fn list_item_fence_and_longer_repl_example_do_not_hide_later_block() {
        // A fenced block inside a Markdown list item must not hide a later top-level ```repl.
        let list_fence = "- ```text\n  example\n  ```\n\n```repl\nprint(1)\n```";
        assert!(has_repl_block(list_fence));
        let blocks = extract_repl_blocks(list_fence);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].code, "print(1)");
        assert_eq!(
            &list_fence[blocks[0].start_offset..blocks[0].end_offset],
            "```repl\nprint(1)\n```"
        );

        // A 4-backtick ````repl example inside a ```text fence must not hide a later ```repl.
        let longer_example =
            "```text\n````repl\nprint(\"example\")\n```\n```repl\nprint(\"real\")\n```";
        assert!(has_repl_block(longer_example));
        let blocks = extract_repl_blocks(longer_example);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].code, "print(\"real\")");
        assert_eq!(
            &longer_example[blocks[0].start_offset..blocks[0].end_offset],
            "```repl\nprint(\"real\")\n```"
        );

        // Opening fence preserves trailing Unicode whitespace compatibility via trim().
        let nbsp_open = "```repl\u{00a0}\nprint(1)\n```";
        assert!(has_repl_block(nbsp_open));
        let blocks = extract_repl_blocks(nbsp_open);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].code, "print(1)");
        assert_eq!(
            &nbsp_open[blocks[0].start_offset..blocks[0].end_offset],
            nbsp_open
        );
    }

    #[test]
    fn multibyte_utf8_neighbors_and_inner_indentation_preserved() {
        let text = "前文 🐋\n```repl\n    def f():\n        return '你好 🚀'\n\n    print(f())\n```\n后文 ✅";
        let blocks = extract_repl_blocks(text);
        assert_eq!(blocks.len(), 1);
        assert_eq!(
            blocks[0].code,
            "    def f():\n        return '你好 🚀'\n\n    print(f())"
        );
        assert_eq!(
            &text[blocks[0].start_offset..blocks[0].end_offset],
            "```repl\n    def f():\n        return '你好 🚀'\n\n    print(f())\n```"
        );
    }
}
