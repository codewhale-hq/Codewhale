/// Char-index bounds of the word (or CJK run) containing char `pos`.
///
/// Takes and returns char indices, the unit of `App::cursor_position` and
/// `App::selection_anchor`, so a multi-byte composer never mixes the two.
pub(super) fn composer_word_bounds(text: &str, pos: usize) -> (usize, usize) {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return (0, 0);
    }
    let is_word = |ch: char| ch.is_alphanumeric() || (ch as u32) >= 0x80;
    let idx = pos.min(chars.len() - 1);
    if !is_word(chars[idx]) {
        return (idx, idx + 1);
    }
    let mut start = idx;
    while start > 0 && is_word(chars[start - 1]) {
        start -= 1;
    }
    let mut end = idx + 1;
    while end < chars.len() && is_word(chars[end]) {
        end += 1;
    }
    (start, end)
}

/// Char-index bounds of the logical line containing char `pos` (excluding
/// the newline).
pub(super) fn composer_line_bounds(text: &str, pos: usize) -> (usize, usize) {
    let chars: Vec<char> = text.chars().collect();
    let pos = pos.min(chars.len());
    let start = chars[..pos]
        .iter()
        .rposition(|&ch| ch == '\n')
        .map_or(0, |i| i + 1);
    let end = chars[pos..]
        .iter()
        .position(|&ch| ch == '\n')
        .map_or(chars.len(), |offset| pos + offset);
    (start, end)
}
