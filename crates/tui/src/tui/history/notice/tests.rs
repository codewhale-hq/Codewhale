use super::*;
use crate::tui::history::TranscriptRenderOptions;
use crate::tui::history::text::{history_cell_to_clipboard_text, history_cell_to_text};

const KINDS: [NoticeKind; 3] = [
    NoticeKind::Information,
    NoticeKind::NeedsAction,
    NoticeKind::Error,
];

fn options(locale: Locale) -> TranscriptRenderOptions {
    TranscriptRenderOptions {
        locale,
        ..TranscriptRenderOptions::default()
    }
}

fn first_row(cell: &HistoryCell, locale: Locale) -> String {
    cell.lines_with_copy_metadata(80, options(locale))[0]
        .line
        .to_string()
}

fn copied(rows: &[RenderedTranscriptLine]) -> String {
    let mut out = String::new();
    for (index, row) in rows.iter().enumerate() {
        let mut column = 0;
        for span in &row.line.spans {
            if column >= row.copy_prefix_width {
                out.push_str(&span.content);
            }
            column += span.width();
        }
        if index + 1 < rows.len() {
            out.push_str(row.copy_separator_after.as_str());
        }
    }
    out
}

#[test]
fn regular_notices_start_with_their_own_mark_and_word_in_each_language() {
    for locale in Locale::shipped_complete() {
        let mut words = std::collections::BTreeSet::new();
        for kind in KINDS {
            let word = kind.word(*locale);
            assert!(!word.trim().is_empty(), "{} {kind:?}", locale.tag());
            let cell = HistoryCell::Notice(NoticeCell::new(kind, "Title", ""));
            let row = first_row(&cell, *locale);
            let expected = format!("{} {word}  Title", kind.glyph());
            assert_eq!(row, expected, "{}", locale.tag());
            words.insert(word.into_owned());
        }
        assert_eq!(words.len(), KINDS.len(), "{}: {words:?}", locale.tag());
    }
}

#[test]
fn older_note_and_error_cells_use_the_translated_word() {
    let note = HistoryCell::System {
        content: "saved".to_string(),
    };
    let error = HistoryCell::Error {
        message: "boom".to_string(),
        severity: codewhale_error_taxonomy::ErrorSeverity::Error,
        code: None,
    };
    assert_eq!(first_row(&note, Locale::En), "· Note  saved");
    assert_eq!(first_row(&error, Locale::En), "✕ Error  boom");
    for locale in Locale::shipped_complete() {
        for (cell, kind, words) in [
            (&note, NoticeKind::Information, "saved"),
            (&error, NoticeKind::Error, "boom"),
        ] {
            let expected = format!("{} {}  {words}", kind.glyph(), kind.word(*locale));
            assert_eq!(first_row(cell, *locale), expected);
        }
    }
}

#[test]
fn long_paths_and_links_wrap_without_losing_or_adding_characters() {
    let notice = NoticeCell::new(
        NoticeKind::Error,
        "Could not read /Users/someone/projects/a-very-long-folder-name/settings.toml",
        "The file is there but this account cannot open it. Check who owns it.",
    )
    .with_hint("Read more: https://example.com/docs/errors/permission-denied/on-a-long-path?x=1")
    .with_detail("one\ntwo  three\n\nfour");
    for locale in Locale::shipped_complete() {
        for width in [12, 24, 40, 80] {
            let rows = notice.render(width, *locale);
            for row in &rows {
                assert!(
                    row.line.width() <= usize::from(width),
                    "{} {width}: {}",
                    locale.tag(),
                    row.line
                );
            }
            assert_eq!(
                copied(&rows),
                notice.source_text(),
                "{} {width}",
                locale.tag()
            );
        }
    }
}

#[test]
fn a_wrapped_link_opens_its_full_address_from_every_row() {
    let target = "https://example.com/docs/a/very/long/address/that/needs/more/than/one/row";
    let notice = NoticeCell::new(NoticeKind::Information, "See the guide", "")
        .with_detail(format!("({target})."));
    let rows = notice.render(30, Locale::En);
    let mut shown = String::new();
    for row in &rows {
        let text = row.line.to_string();
        for link in &row.links {
            assert_eq!(link.target, target);
            shown.extend(
                text.chars()
                    .skip(link.col_start)
                    .take(link.col_end + 1 - link.col_start),
            );
        }
    }
    assert!(rows.iter().filter(|row| !row.links.is_empty()).count() > 1);
    assert_eq!(shown, target);
}

#[test]
fn inline_code_drops_its_backticks_and_stray_ones_stay() {
    let notice = NoticeCell::new(NoticeKind::Error, "Use `/provider` now", "a ` b");
    let rows = notice.render(80, Locale::En);
    assert_eq!(rows[0].line.to_string(), "✕ Error  Use /provider now");
    assert_eq!(rows[1].line.to_string(), "  a ` b");
}

#[test]
fn control_characters_never_reach_the_screen() {
    let notice = NoticeCell::new(NoticeKind::Error, "bad \u{1b}[2J text", "\u{202e}hidden\r");
    for row in notice.render(80, Locale::En) {
        let text = row.line.to_string();
        assert_eq!(codewhale_ratatui::text::display_safe(&text), text.as_str());
    }
}

#[test]
fn zero_width_characters_are_shown_but_hindi_and_emoji_joiners_stay_plain() {
    for (raw, shown) in [
        ("pay\u{200b}pal", "pay‹ZWSP›pal"),
        ("\u{feff}settings.toml", "‹BOM›settings.toml"),
        ("pay\u{200d}pal", "pay‹ZWJ›pal"),
    ] {
        let notice = NoticeCell::new(NoticeKind::Error, "Title", raw);
        let rows = notice.render(80, Locale::En);
        assert_eq!(rows[1].line.to_string(), format!("  {shown}"));
    }
    for raw in [
        "क्\u{200d}ष और क्\u{200c}ष",
        "\u{1f469}\u{200d}\u{1f4bb} \u{2764}\u{fe0f}",
    ] {
        let notice = NoticeCell::new(NoticeKind::Error, "Title", raw);
        let rows = notice.render(80, Locale::Hi);
        assert_eq!(rows[1].line.to_string(), format!("  {raw}"));
    }
}

#[test]
fn a_hidden_character_is_shown_without_changing_the_rest_of_the_line() {
    for (raw, shown) in [
        (
            "\u{feff}क्\u{200d}ष \u{2764}\u{fe0f} pay\u{200b}pal",
            "‹BOM›क्\u{200d}ष \u{2764}\u{fe0f} pay‹ZWSP›pal",
        ),
        (
            "\u{1f469}\u{200d}\u{1f4bb} pay\u{200d}pal",
            "\u{1f469}\u{200d}\u{1f4bb} pay‹ZWJ›pal",
        ),
        ("pay\u{200b}\u{200d}pal", "pay‹ZWSP›‹ZWJ›pal"),
    ] {
        let notice = NoticeCell::new(NoticeKind::Error, "Title", raw);
        let rows = notice.render(80, Locale::Hi);
        assert_eq!(rows[1].line.to_string(), format!("  {shown}"));
    }
}

#[test]
fn a_failed_command_is_an_error_notice_and_a_good_one_stays_a_note() {
    let failed = command_result_cell("Error: No such file\nTry /help".to_string(), true);
    let HistoryCell::Notice(notice) = &failed else {
        panic!("a failed command must be a notice: {failed:?}");
    };
    assert_eq!(notice.kind, NoticeKind::Error);
    assert_eq!(notice.title, "No such file");
    assert_eq!(notice.body, "Try /help");
    assert!(failed.reports_failure());
    assert_eq!(first_row(&failed, Locale::En), "✕ Error  No such file");

    let good = command_result_cell("Error: is part of this text".to_string(), false);
    assert!(matches!(
        &good,
        HistoryCell::System { content } if content == "Error: is part of this text"
    ));
    assert!(!good.reports_failure());
}

#[test]
fn copying_a_notice_gives_its_words_without_marks_or_wrapping() {
    let cell = HistoryCell::Notice(
        NoticeCell::new(
            NoticeKind::NeedsAction,
            "No model is connected",
            "This message was not sent and is back in the message box.",
        )
        .with_hint("Connect a model: /connect"),
    );
    let expected = "No model is connected\nThis message was not sent and is back in the message box.\nConnect a model: /connect";
    assert_eq!(history_cell_to_clipboard_text(&cell, 12), expected);
    assert_eq!(history_cell_to_text(&cell, 12), expected);
}

#[test]
fn only_a_wrapped_nonempty_summary_moves_the_receipt_viewport() {
    let header = codewhale_engine::compaction::SUMMARY_HEADER;
    for summary in [
        None,
        Some("Older checkpoint\n\nretained work".to_owned()),
        Some(format!("First fact\n{header}\n\nmore")),
        Some(format!("{header}\n\n   ")),
    ] {
        let notice = NoticeCell::made_room("one", "receipt".into(), summary);
        assert_eq!(notice.compaction_detail().unwrap().1, 0);
    }
}

#[test]
fn made_room_is_one_localized_row_without_the_checkpoint_in_transcript_copies() {
    let notice = NoticeCell::made_room("one", "receipt".into(), Some("kept summary".into()));
    let mark = if crate::tui::color_compat::ascii_safe_enabled() {
        ">"
    } else {
        "›"
    };
    for &locale in Locale::shipped_complete() {
        let expected = format!("{} {mark}", tr(locale, MessageId::NoticeMadeRoom));
        assert_eq!(copied(&notice.render(80, locale)), expected);
        for width in [1, 3, 5, 12, 40, 80, 120] {
            let rows = notice.render(width, locale);
            assert_eq!(rows.len(), 1);
            assert!(rows[0].line.width() <= usize::from(width));
            assert!(rows[0].line.to_string().ends_with(mark));
        }
    }
    let cell = HistoryCell::Notice(notice);
    assert_eq!(history_cell_to_text(&cell, 12), "receipt");
    assert_eq!(history_cell_to_clipboard_text(&cell, 12), "receipt");
}
