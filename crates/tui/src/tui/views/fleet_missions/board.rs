use std::cell::Cell;
use std::collections::HashSet;

use super::*;
use crate::tui::app::fleet_board::calls_the_person;
use crate::tui::app::fleet_journal::{self, SavedPage};

#[derive(Default)]
pub(super) struct Saved {
    session: Option<String>,
    posts: Vec<FleetBoardPost>,
    opened: bool,
    earlier: bool,
    failed: bool,
    pending: Option<oneshot::Receiver<std::io::Result<SavedPage>>>,
    width: Cell<u16>,
    hit: Cell<Option<Rect>>,
}

impl Saved {
    pub(super) fn hit(&self, position: ratatui::layout::Position) -> bool {
        self.hit.get().is_some_and(|rect| rect.contains(position))
    }

    pub(super) fn clear_hit(&self) {
        self.hit.set(None);
    }
}

fn rows(lines: &[Line<'static>], width: u16) -> usize {
    Paragraph::new(lines.to_vec())
        .wrap(Wrap { trim: false })
        .line_count(width.max(1))
        .max(1)
}

impl FleetMissionsView {
    pub(crate) fn with_saved_board(mut self, session: Option<String>) -> Self {
        self.saved.session = session;
        self
    }

    pub(super) fn board_posts(&self) -> impl Iterator<Item = &FleetBoardPost> {
        let live: HashSet<PostId> = self.live_board.posts.iter().map(PostId::of).collect();
        self.saved
            .posts
            .iter()
            .filter(move |post| !live.contains(&PostId::of(post)))
            .chain(&self.live_board.posts)
    }

    pub(super) fn preserve_displaced(
        &mut self,
        incoming: &LiveFleetBoardState,
        session: Option<&str>,
    ) {
        if self.saved.session.as_deref() != session {
            self.saved = Saved {
                session: session.map(str::to_owned),
                ..Saved::default()
            };
            self.board_scroll = None;
            self.board_filter = None;
            return;
        }
        if session.is_none()
            || !self.saved.opened
            || self.live_board.posts.is_empty()
            || self.live_board.posts.front().map(PostId::of)
                == incoming.posts.front().map(PostId::of)
        {
            return;
        }
        let mut seen: HashSet<_> = self
            .saved
            .posts
            .iter()
            .chain(&incoming.posts)
            .map(PostId::of)
            .collect();
        self.saved.posts.extend(
            self.live_board
                .posts
                .iter()
                .filter(|post| seen.insert(PostId::of(post)))
                .cloned(),
        );
    }

    pub(super) fn load_latest(&mut self) {
        if !self.saved.opened {
            self.saved.opened = true;
            self.request_saved(self.live_board.posts.front().map(PostId::of));
        }
    }

    pub(super) fn load_earlier(&mut self) {
        if self.saved.earlier || self.saved.failed {
            let before = self.saved.posts.first().map(PostId::of);
            self.request_saved(before);
        }
    }

    fn request_saved(&mut self, before: Option<PostId>) {
        if self.saved.pending.is_none()
            && let Some(session) = self.saved.session.as_deref()
        {
            self.saved.failed = false;
            self.saved.pending = Some(fleet_journal::load(session, before));
        }
    }

    pub(super) fn poll_saved(&mut self) -> bool {
        let Some(pending) = self.saved.pending.as_mut() else {
            return false;
        };
        let result = match pending.try_recv() {
            Err(oneshot::error::TryRecvError::Empty) => return false,
            Err(error) => Err(std::io::Error::other(error)),
            Ok(result) => result,
        };
        self.saved.pending = None;
        match result {
            Ok(page) => self.add_saved(page),
            Err(error) => {
                tracing::warn!(%error, "could not read saved Fleet board posts");
                self.saved.failed = true;
            }
        }
        true
    }

    fn add_saved(&mut self, page: SavedPage) {
        let width = self.saved.width.get();
        let before = self.board_height(width);
        self.saved.earlier = page.earlier;
        let mut seen: HashSet<_> = self
            .saved
            .posts
            .iter()
            .chain(&self.live_board.posts)
            .map(PostId::of)
            .collect();
        self.saved.posts.splice(
            0..0,
            page.posts
                .into_iter()
                .filter(|post| seen.insert(PostId::of(post))),
        );
        if let Some(at) = self.board_scroll {
            let added = self.board_height(width).saturating_sub(before);
            self.board_scroll = Some(at.saturating_add(added));
        }
    }

    fn board_height(&self, width: u16) -> usize {
        self.render_board_blocks()
            .iter()
            .map(|(_, block)| rows(block, width))
            .sum()
    }

    fn earlier_line(&self) -> Option<Line<'static>> {
        let (words, color) = if self.saved.pending.is_some() {
            ("…".to_owned(), palette::TEXT_MUTED)
        } else if self.saved.failed {
            (
                tr(self.locale, MessageId::FleetMailLoadFailed).into_owned(),
                palette::STATUS_ERROR,
            )
        } else if self.saved.earlier {
            let words = tr(self.locale, MessageId::FleetBoardEarlier);
            (format!("↑ {words}"), palette::WHALE_ACTION)
        } else {
            return None;
        };
        Some(Line::styled(words, Style::default().fg(color)))
    }

    pub(super) fn render_board_blocks(&self) -> Vec<(PostId, Vec<Line<'static>>)> {
        self.filtered_posts()
            .into_iter()
            .map(|post| (PostId::of(post), self.board_block(post)))
            .collect()
    }

    fn board_block(&self, post: &FleetBoardPost) -> Vec<Line<'static>> {
        let kind_color = match post.kind {
            FleetBoardPostKind::Brief | FleetBoardPostKind::Plan => palette::WHALE_ACTION,
            FleetBoardPostKind::Stall => palette::STATUS_WARNING,
            FleetBoardPostKind::System => palette::TEXT_MUTED,
            FleetBoardPostKind::Message => palette::TEXT_PRIMARY,
        };
        let mut header = vec![
            Span::styled(
                format!("#{} ", post.seq),
                Style::default()
                    .fg(palette::TEXT_MUTED)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("@{}", label(&post.author)),
                Style::default().fg(kind_color).add_modifier(Modifier::BOLD),
            ),
        ];
        if !post.mentions.is_empty() {
            let targets = post
                .mentions
                .iter()
                .map(|mention| format!("@{}", label(mention)))
                .collect::<Vec<_>>()
                .join(" ");
            let style = if calls_the_person(post) {
                Style::default()
                    .fg(palette::WHALE_ACTION)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(palette::TEXT_SECONDARY)
            };
            header.push(Span::styled(format!(" → {targets}"), style));
        }
        if let Some(channel) = post.channel.as_deref() {
            header.push(Span::styled(
                format!(" #{}", label(channel)),
                Style::default().fg(palette::WHALE_ACTION),
            ));
        }
        let mut block = vec![Line::from(header)];
        block.extend(post.body.lines().map(|line| {
            Line::styled(
                format!("  {}", board_text(line)),
                Style::default().fg(palette::TEXT_PRIMARY),
            )
        }));
        block.push(Line::from(""));
        block
    }

    pub(super) fn render_board(&self, area: Rect, buf: &mut Buffer) {
        let mut body = area;
        if let Some(line) = self.earlier_line()
            && body.height > 1
        {
            let row = Rect { height: 1, ..body };
            Paragraph::new(line).render(row, buf);
            if self.saved.pending.is_none() {
                self.saved.hit.set(Some(row));
            }
            body.y += 1;
            body.height -= 1;
        }
        self.saved.width.set(body.width);
        let blocks = self.render_board_blocks();
        if blocks.is_empty() {
            self.board_max.set(0);
            if self.saved.pending.is_none() {
                let words = tr(
                    self.locale,
                    if self.board_filter.is_some() {
                        MessageId::FleetBoardNoMatch
                    } else {
                        MessageId::FleetBoardEmpty
                    },
                );
                Paragraph::new(Line::styled(
                    words.into_owned(),
                    Style::default().fg(palette::TEXT_MUTED),
                ))
                .wrap(Wrap { trim: false })
                .render(body, buf);
            }
            return;
        }
        let heights: Vec<usize> = blocks
            .iter()
            .map(|(_, block)| rows(block, body.width))
            .collect();
        let shown = usize::from(body.height);
        let max = heights.iter().sum::<usize>().saturating_sub(shown);
        self.board_max.set(max);
        let offset = self.board_scroll.unwrap_or(max).min(max);
        if offset == max && self.board_filter.is_none() {
            self.live_board.mark_read();
        }
        let mut hitboxes = self.board_post_hitboxes.borrow_mut();
        let mut top = 0usize;
        for ((id, block), height) in blocks.into_iter().zip(heights) {
            let (from, to) = (top.max(offset), (top + height).min(offset + shown));
            if from < to {
                let rect = Rect {
                    x: body.x,
                    y: body.y + u16::try_from(from - offset).unwrap_or(u16::MAX),
                    width: body.width,
                    height: u16::try_from(to - from).unwrap_or(u16::MAX),
                };
                Paragraph::new(block)
                    .wrap(Wrap { trim: false })
                    .scroll((u16::try_from(from - top).unwrap_or(u16::MAX), 0))
                    .render(rect, buf);
                hitboxes.push((rect, id));
            }
            top += height;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyModifiers;

    fn post(seq: u64, at: u64) -> FleetBoardPost {
        FleetBoardPost {
            seq,
            author: "worker".into(),
            mentions: Vec::new(),
            channel: None,
            body: format!("body {at}\nsecond line"),
            kind: FleetBoardPostKind::Message,
            created_at_ms: at,
        }
    }

    fn view(live: LiveFleetBoardState) -> FleetMissionsView {
        let mut view = FleetMissionsView::new(std::env::temp_dir(), Locale::En, live, true);
        view.pending = None;
        view.tab = FleetBoardTab::Board;
        view
    }

    fn screen(view: &FleetMissionsView, width: u16, height: u16) -> String {
        let area = Rect::new(0, 0, width, height);
        let mut buf = Buffer::empty(area);
        view.render(area, &mut buf);
        area.rows()
            .map(|row| {
                row.positions()
                    .map(|at| buf[at].symbol())
                    .collect::<String>()
                    + "\n"
            })
            .collect()
    }

    #[tokio::test]
    async fn an_empty_board_and_a_filter_without_matches_say_so() {
        let mut view = view(LiveFleetBoardState::default());
        assert!(screen(&view, 100, 24).contains("No board messages yet."));
        view.live_board.apply_post(post(1, 1));
        view.board_filter = Some("@nobody".into());
        assert!(screen(&view, 100, 24).contains("No board messages match this filter."));
        for (width, height) in [(80, 24), (40, 12), (20, 6), (8, 4), (1, 1)] {
            screen(&view, width, height);
        }
    }

    #[tokio::test]
    async fn earlier_pages_join_the_live_feed_without_moving_the_reader() {
        let mut live = LiveFleetBoardState::default();
        for seq in 1..=20 {
            live.apply_post(post(seq, 1_000 + seq));
        }
        let mut view = view(live);
        screen(&view, 100, 24);
        view.add_saved(SavedPage {
            posts: (1..=30).map(|seq| post(seq, 500 + seq)).collect(),
            earlier: true,
        });
        assert!(view.board_scroll.is_none());
        view.add_saved(SavedPage {
            posts: (1..=5).map(|seq| post(seq, 1_000 + seq)).collect(),
            earlier: true,
        });
        let order: Vec<_> = view.board_posts().map(|post| post.created_at_ms).collect();
        assert!(order.iter().copied().eq((501..=530).chain(1_001..=1_020)));
        view.board_scroll = Some(0);
        let top = screen(&view, 100, 24);
        assert!(top.contains("Show earlier messages"), "{top}");
        assert!(top.contains("body 501"), "{top}");
        view.add_saved(SavedPage {
            posts: (1..=50).map(|seq| post(seq, seq)).collect(),
            earlier: false,
        });
        let after = screen(&view, 100, 24);
        assert!(after.contains("body 501"), "{after}");
        assert!(!after.contains("Show earlier messages"), "{after}");
        view.handle_key(KeyEvent::from(KeyCode::Home));
        let first = screen(&view, 100, 24);
        assert!(first.contains("body 1 "), "{first}");
        let (rect, id) = view.board_post_hitboxes.borrow()[0];
        assert_eq!(id, PostId::of(&post(1, 1)));
        let opened = view.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: rect.x,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        });
        assert!(matches!(
            opened,
            ViewAction::Emit(ViewEvent::OpenTextPager { content, .. }) if content.starts_with("body 1\n")
        ));
    }

    #[tokio::test]
    async fn saved_posts_come_back_on_a_new_view_and_reach_the_first_one() {
        let session = format!("board-view-{}", uuid::Uuid::new_v4());
        for seq in 1..=120 {
            fleet_journal::save(&session, &post(seq, seq));
        }
        let mut view = view(LiveFleetBoardState::default()).with_saved_board(Some(session));
        view.tab = FleetBoardTab::Overview;
        view.change_tab(FleetBoardTab::Board);
        async fn settle(view: &mut FleetMissionsView) {
            let pending = view.saved.pending.take().expect("a page on its way");
            let page = pending.await.unwrap().unwrap();
            view.add_saved(page);
        }
        settle(&mut view).await;
        assert!(screen(&view, 100, 24).contains("body 120"));
        for _ in 0..2 {
            assert!(view.saved.earlier);
            view.handle_key(KeyEvent::from(KeyCode::Home));
            settle(&mut view).await;
        }
        assert!(!view.saved.earlier);
        view.handle_key(KeyEvent::from(KeyCode::Home));
        assert!(view.saved.pending.is_none());
        assert!(screen(&view, 100, 24).contains("body 1 "));
        assert_eq!(view.board_posts().count(), 120);
    }

    #[tokio::test]
    async fn saved_history_starts_immediately_before_the_live_window() {
        let session = format!("board-overlap-{}", uuid::Uuid::new_v4());
        let mut live = LiveFleetBoardState::default();
        for seq in 1..=560 {
            let item = post(seq, seq);
            fleet_journal::save(&session, &item);
            live.apply_post(item);
        }
        let mut view = view(live).with_saved_board(Some(session));
        view.load_latest();
        let page = view.saved.pending.take().unwrap().await.unwrap().unwrap();
        view.add_saved(page);
        assert!(view.board_posts().map(|item| item.seq).eq(11..=560));
        view.load_earlier();
        let page = view.saved.pending.take().unwrap().await.unwrap().unwrap();
        view.add_saved(page);
        assert!(!view.saved.earlier);
        assert!(view.board_posts().map(|item| item.seq).eq(1..=560));
    }

    #[tokio::test]
    async fn new_posts_keep_the_first_visible_post_when_the_live_window_rolls_over() {
        let session = format!("board-scroll-{}", uuid::Uuid::new_v4());
        let mut live = LiveFleetBoardState::default();
        for seq in 1..=500 {
            live.apply_post(post(seq, seq));
        }
        let mut view = view(live.clone()).with_saved_board(Some(session.clone()));
        view.saved.opened = true;
        view.board_scroll = Some(0);
        let first = screen(&view, 100, 24);
        assert!(first.contains("body 1 "));
        for seq in 501..=503 {
            live.apply_post(post(seq, seq));
            view.sync_live_board(live.clone(), true, Some(&session));
        }
        view.add_saved(SavedPage {
            posts: vec![post(1, 1), post(2, 2)],
            earlier: false,
        });
        assert!(view.board_posts().map(|item| item.seq).eq(1..=503));
        assert!(screen(&view, 100, 24).contains("body 1 "));
        assert_eq!(view.board_scroll, Some(0));
        view.sync_live_board(LiveFleetBoardState::default(), true, None);
        assert_eq!(view.board_posts().count(), 0);
    }

    #[tokio::test]
    async fn unread_mentions_show_on_the_tab_until_the_board_is_read() {
        let mut live = LiveFleetBoardState::default();
        for seq in 1..=3 {
            let mut post = post(seq, seq);
            if seq > 1 {
                post.mentions = vec!["coordinator".into()];
            }
            live.apply_post(post);
        }
        let mut view = view(live.clone());
        view.tab = FleetBoardTab::Overview;
        assert!(screen(&view, 100, 24).contains("2 Board @2"));
        view.tab = FleetBoardTab::Board;
        screen(&view, 100, 24);
        assert!(screen(&view, 100, 24).contains("2 Board ●"));
        assert_eq!(live.unread_mentions(), 0);
    }

    #[tokio::test]
    async fn a_member_row_is_chosen_by_one_click_and_opened_by_the_next() {
        let mut live = LiveFleetBoardState::default();
        for name in ["a", "b"] {
            live.apply_member(FleetBoardMemberCursor {
                name: name.into(),
                agent_id: Some(name.into()),
                role: "explore".into(),
                model: String::new(),
                workspace: String::new(),
                state: FleetBoardMemberState::Working,
                parked_on: None,
                last_read_seq: 0,
                last_post_seq: 0,
                updated_at_ms: 1,
            });
        }
        let mut view = view(live);
        view.tab = FleetBoardTab::Overview;
        screen(&view, 100, 24);
        let (rect, _) = view.overview_hitboxes.borrow()[1];
        let click = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: rect.x,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        };
        assert!(matches!(view.handle_mouse(click), ViewAction::Redraw));
        assert_eq!(view.overview_selected, 1);
        assert!(matches!(
            view.handle_mouse(click),
            ViewAction::Emit(ViewEvent::OpenAgentTranscript { agent_id }) if agent_id == "b"
        ));
    }
}
