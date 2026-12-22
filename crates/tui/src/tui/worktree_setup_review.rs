//! Review and approval of a checkout's `.codewhale/worktrees.toml`.

use std::cell::Cell;
use std::path::{Path, PathBuf};

use codewhale_engine::hooks::worktree_setup::{
    approve_project_worktrees, approved_project_worktrees, review_project_worktrees,
    revoke_project_worktrees,
};
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_palette as palette;
use codewhale_tui_kit::ui_text::truncate_line_to_width;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Paragraph, Widget},
};
use unicode_width::UnicodeWidthChar;

pub(crate) struct WorktreeSetupReview {
    checkout: PathBuf,
    digest: String,
    contents: String,
    approved: bool,
    scroll: usize,
    last_scroll: Cell<usize>,
    page: Cell<usize>,
    read_to_end: Cell<bool>,
    status: Option<(String, bool)>,
}

impl WorktreeSetupReview {
    pub(crate) fn open(locale: Locale, checkout: &Path) -> Result<Self, String> {
        if !checkout.join(".codewhale").join("worktrees.toml").exists() {
            return Err(tr(locale, MessageId::WorktreeSetupMissing).into_owned());
        }
        let reviewed = review_project_worktrees(checkout)?;
        let approved = approved_project_worktrees(checkout)
            .is_ok_and(|current| current.digest == reviewed.digest);
        Ok(Self {
            checkout: checkout.to_path_buf(),
            digest: reviewed.digest,
            contents: visible_text(&reviewed.contents),
            approved,
            scroll: 0,
            last_scroll: Cell::new(0),
            page: Cell::new(1),
            read_to_end: Cell::new(false),
            status: None,
        })
    }

    pub(crate) fn handle_key(&mut self, locale: Locale, key: KeyEvent) {
        let last = self.last_scroll.get();
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.scroll = self.scroll.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => self.scroll = (self.scroll + 1).min(last),
            KeyCode::PageUp => self.scroll = self.scroll.saturating_sub(self.page.get()),
            KeyCode::PageDown | KeyCode::Char(' ') => {
                self.scroll = (self.scroll + self.page.get()).min(last);
            }
            KeyCode::Char('a') if !self.read_to_end.get() => {
                self.say(locale, MessageId::WorktreeSetupReadToEnd, true);
            }
            KeyCode::Char('a')
                if !codewhale_runtime::config::is_workspace_trusted(&self.checkout) =>
            {
                self.say(locale, MessageId::WorktreeSetupNeedsTrust, true);
            }
            KeyCode::Char('a') => match approve_project_worktrees(&self.checkout, &self.digest) {
                Ok(()) => {
                    self.approved = true;
                    self.say(locale, MessageId::WorktreeSetupApprovedNotice, false);
                }
                Err(error) => self.status = Some((error, true)),
            },
            KeyCode::Char('r') if self.approved => match revoke_project_worktrees(&self.checkout) {
                Ok(()) => {
                    self.approved = false;
                    self.say(locale, MessageId::WorktreeSetupRevokedNotice, false);
                }
                Err(error) => self.status = Some((error, true)),
            },
            _ => {}
        }
    }

    fn say(&mut self, locale: Locale, message: MessageId, is_error: bool) {
        self.status = Some((tr(locale, message).into_owned(), is_error));
    }

    pub(crate) fn render(&self, locale: Locale, area: Rect, buf: &mut Buffer) {
        let width = usize::from(area.width);
        let muted = Style::default().fg(palette::TEXT_MUTED);
        let warning = Style::default().fg(palette::STATUS_WARNING);
        let styled = |rows: Vec<String>, style: Style| {
            rows.into_iter()
                .map(move |row| Line::from(Span::styled(row, style)))
                .collect::<Vec<_>>()
        };
        let mut head = vec![
            Line::from(Span::styled(
                tr(locale, MessageId::WorktreeSetupTitle),
                Style::default()
                    .fg(palette::TEXT_PRIMARY)
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(Span::styled(
                truncate_line_to_width(&self.checkout.display().to_string(), width),
                Style::default().fg(palette::WHALE_LIVE),
            )),
        ];
        head.extend(styled(
            wrap_rows(&tr(locale, MessageId::WorktreeSetupNote), width),
            muted,
        ));
        head.push(Line::from(""));

        let (status, style) = match &self.status {
            Some((status, true)) => (status.clone(), warning),
            Some((status, false)) => (status.clone(), muted),
            None if self.approved => (
                tr(locale, MessageId::WorktreeSetupApprovedState).into_owned(),
                muted,
            ),
            None => (
                tr(locale, MessageId::WorktreeSetupNotApprovedState).into_owned(),
                warning,
            ),
        };
        let mut foot = vec![Line::from("")];
        foot.extend(styled(wrap_rows(&status, width), style));
        foot.push(Line::from(Span::styled(
            truncate_line_to_width(&tr(locale, MessageId::WorktreeSetupFooter), width),
            Style::default().fg(palette::TEXT_HINT),
        )));

        let page = usize::from(area.height).saturating_sub(head.len() + foot.len());
        let rows = wrap_rows(&self.contents, width);
        let last = rows.len().saturating_sub(page);
        let scroll = self.scroll.min(last);
        self.last_scroll.set(last);
        self.page.set(page.max(1));
        if page > 0 && scroll == last {
            self.read_to_end.set(true);
        }
        let mut lines = head;
        lines.extend(styled(
            rows.into_iter().skip(scroll).take(page).collect(),
            Style::default().fg(palette::TEXT_PRIMARY),
        ));
        lines.extend(foot);
        Paragraph::new(lines).render(area, buf);
    }
}

fn visible_text(contents: &str) -> String {
    let mut out = String::with_capacity(contents.len());
    for ch in contents.chars() {
        match ch {
            '\n' => out.push('\n'),
            '\t' => out.push_str("    "),
            ch if ch.is_control() || ch.width().unwrap_or(0) == 0 => {
                out.extend(ch.escape_unicode());
            }
            ch => out.push(ch),
        }
    }
    out
}

pub(crate) fn wrap_rows(text: &str, width: usize) -> Vec<String> {
    let width = width.max(2);
    let mut rows = Vec::new();
    for line in text.lines() {
        let mut row = String::new();
        let mut used = 0;
        for ch in line.chars() {
            let cell = ch.width().unwrap_or(0);
            if used + cell > width {
                let carry = row
                    .rfind(' ')
                    .filter(|&at| at > 0 && ch != ' ')
                    .map(|at| row.split_off(at + 1))
                    .unwrap_or_default();
                rows.push(std::mem::replace(&mut row, carry));
                used = row.chars().map(|ch| ch.width().unwrap_or(0)).sum();
            }
            row.push(ch);
            used += cell;
        }
        rows.push(row);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyModifiers;

    fn press(review: &mut WorktreeSetupReview, code: KeyCode) {
        review.handle_key(Locale::En, KeyEvent::new(code, KeyModifiers::NONE));
    }

    fn draw(review: &WorktreeSetupReview) -> String {
        let area = Rect::new(0, 0, 60, 14);
        let mut buf = Buffer::empty(area);
        review.render(Locale::En, area, &mut buf);
        buf.content().iter().map(|cell| cell.symbol()).collect()
    }

    #[test]
    fn approval_needs_the_whole_file_shown_and_a_trusted_folder() {
        let _lock = crate::test_support::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", home.path());
        let dir = tempfile::tempdir().unwrap();
        let checkout = dir.path().canonicalize().unwrap();
        assert!(WorktreeSetupReview::open(Locale::En, &checkout).is_err());

        std::fs::create_dir(checkout.join(".codewhale")).unwrap();
        let commands = (0..30)
            .map(|index| format!("  \"echo step-{index}\",\n"))
            .collect::<String>();
        std::fs::write(
            checkout.join(".codewhale/worktrees.toml"),
            format!("setup = [\n{commands}  \"echo last\u{202e}\",\n]\n"),
        )
        .unwrap();
        let mut review = WorktreeSetupReview::open(Locale::En, &checkout).unwrap();

        assert!(!draw(&review).contains("echo last"));
        press(&mut review, KeyCode::Char('a'));
        assert!(draw(&review).contains("Scroll to the end"));
        for _ in 0..20 {
            press(&mut review, KeyCode::PageDown);
            draw(&review);
        }
        assert!(draw(&review).contains("echo last\\u{202e}"));

        press(&mut review, KeyCode::Char('a'));
        assert!(!review.approved);
        assert!(draw(&review).contains("/trust on --save"));

        crate::test_support::trust_workspace(&checkout);
        press(&mut review, KeyCode::Char('a'));
        assert!(review.approved);
        assert!(
            WorktreeSetupReview::open(Locale::En, &checkout)
                .unwrap()
                .approved
        );
        press(&mut review, KeyCode::Char('r'));
        assert!(!review.approved);
        assert!(approved_project_worktrees(&checkout).is_err());
    }

    #[test]
    fn wrapping_keeps_every_character() {
        let text = "one two three-four-five-six-seven eight";
        assert_eq!(wrap_rows(text, 9).concat(), text);
        assert!(wrap_rows(text, 9).iter().all(|row| row.len() <= 9));
    }
}
