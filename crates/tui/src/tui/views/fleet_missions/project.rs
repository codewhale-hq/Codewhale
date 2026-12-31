use super::*;
use codewhale_engine::project_board::{BoardEntry, EntryKind, ProjectBoard};

enum Operation {
    Save(EntryKind, String),
    Remove(String),
}

struct Loaded {
    board: ProjectBoard,
    entries: Vec<BoardEntry>,
    refused: Option<String>,
}

impl Loaded {
    fn after(board: ProjectBoard, op: Option<Operation>) -> anyhow::Result<Self> {
        let result = match op {
            Some(Operation::Save(kind, text)) => Some(board.add(kind, &text).map(|_| ())),
            Some(Operation::Remove(id)) => Some(board.remove(&id).map(|_| ())),
            None => None,
        };
        let (entries, refused) = match result {
            None => (board.list()?, None),
            Some(Ok(())) => (
                board
                    .list()
                    .map_err(|_| anyhow::anyhow!("Change saved. Press 4 to reload the board."))?,
                None,
            ),
            Some(Err(err)) => match board.list() {
                Ok(entries) => (entries, Some(err.to_string())),
                Err(_) => return Err(err),
            },
        };
        Ok(Self {
            board,
            entries,
            refused,
        })
    }
}

#[derive(Default)]
pub(super) struct Project {
    pub profile: Option<String>,
    board: Option<ProjectBoard>,
    entries: Vec<BoardEntry>,
    incoming: Vec<(String, String)>,
    selected: usize,
    confirmation: Option<Operation>,
    status: String,
    saving: bool,
    pending: Option<oneshot::Receiver<anyhow::Result<Loaded>>>,
}

impl Project {
    fn request(&mut self, workspace: PathBuf, op: Option<Operation>) {
        if self.pending.is_some() {
            return;
        }
        let profile = self.profile.clone();
        let board = self.board.take();
        self.entries.clear();
        self.saving = op.is_some();
        self.status = if self.saving {
            "Saving…"
        } else {
            "Loading project board…"
        }
        .into();
        let (tx, rx) = oneshot::channel();
        self.pending = Some(rx);
        tokio::spawn(async move {
            let result = codewhale_runtime::runtime_control::owner_work(move || {
                let board = match board {
                    Some(board) => board,
                    None => ProjectBoard::open(&workspace, profile.as_deref())?,
                };
                Loaded::after(board, op)
            })
            .await;
            let _ = tx.send(result);
        });
    }

    pub(super) fn poll(&mut self) -> bool {
        let Some(rx) = self.pending.as_mut() else {
            return false;
        };
        let result = match rx.try_recv() {
            Err(oneshot::error::TryRecvError::Empty) => return false,
            Err(err) => Err(err.into()),
            Ok(result) => result,
        };
        self.pending = None;
        self.saving = false;
        self.entries.clear();
        let selected = std::mem::take(&mut self.selected);
        match result {
            Ok(loaded) => {
                self.board = Some(loaded.board);
                self.entries = loaded.entries;
                self.status.clear();
                if let Some(refused) = loaded.refused {
                    self.status = label(&refused);
                    let count = self.entries.len() + self.incoming.len();
                    self.selected = selected.min(count.saturating_sub(1));
                }
            }
            Err(err) => self.status = label(&err.to_string()),
        }
        true
    }

    fn selected_text(&self) -> Option<&str> {
        self.entries
            .get(self.selected)
            .map(|e| e.text.as_str())
            .or_else(|| {
                self.incoming
                    .get(self.selected.checked_sub(self.entries.len())?)
                    .map(|(_, body)| body.as_str())
            })
    }

    pub(super) fn handle(&mut self, key: KeyEvent, workspace: &Path) -> Option<ViewAction> {
        if self.saving {
            return Some(ViewAction::None);
        }
        if let Some(op) = self.confirmation.take() {
            if key.code == KeyCode::Enter
                && key.kind == KeyEventKind::Press
                && key.modifiers.is_empty()
            {
                self.request(workspace.to_owned(), Some(op));
            }
            return Some(ViewAction::Redraw);
        }
        if self.pending.is_some() {
            return None;
        }
        let count = self.entries.len() + self.incoming.len();
        if count != 0
            && !matches!(
                key.code,
                KeyCode::Left | KeyCode::Right | KeyCode::Tab | KeyCode::BackTab
            )
            && let Some(motion) = codewhale_tui_kit::list_nav::motion(&key)
            && let Some(row) = codewhale_tui_kit::list_nav::apply(self.selected, count, 8, motion)
        {
            self.selected = row;
            if self.board.is_some() {
                self.status.clear();
            }
            return Some(ViewAction::Redraw);
        }
        if !key.modifiers.is_empty() || key.kind != KeyEventKind::Press {
            return None;
        }
        match key.code {
            KeyCode::Enter => {
                return self.selected_text().map(|body| {
                    ViewAction::Emit(ViewEvent::OpenTextPager {
                        title: "Project board".into(),
                        content: body.to_owned(),
                    })
                });
            }
            KeyCode::Char('x') => {
                let entry = self.entries.get(self.selected)?;
                self.confirmation = Some(Operation::Remove(entry.id.clone()));
            }
            KeyCode::Char(c @ ('p' | 'd'))
                if self.selected >= self.entries.len() && self.board.is_some() =>
            {
                let kind = if c == 'p' {
                    EntryKind::Finding
                } else {
                    EntryKind::Decision
                };
                let text = self.selected_text()?.to_owned();
                match ProjectBoard::check_text(&text) {
                    Ok(()) => {
                        self.status.clear();
                        self.confirmation = Some(Operation::Save(kind, text));
                    }
                    Err(err) => self.status = label(&err.to_string()),
                }
            }
            _ => return None,
        }
        Some(ViewAction::Redraw)
    }

    pub(super) fn hints(&self) -> Vec<ActionHint> {
        if self.saving {
            return Vec::new();
        }
        if self.confirmation.is_some() {
            return vec![
                ActionHint::new("Enter", "Confirm"),
                ActionHint::new("Esc", "Cancel"),
            ];
        }
        let mut hints = vec![
            ActionHint::new("↑↓", "Move"),
            ActionHint::new("Enter", "Read"),
        ];
        if self.selected < self.entries.len() {
            hints.push(ActionHint::new("x", "Remove"));
        } else if !self.incoming.is_empty() && self.board.is_some() {
            hints.push(ActionHint::new("p", "Pin finding"));
            hints.push(ActionHint::new("d", "Save decision"));
        }
        hints.push(ActionHint::new("4", "Refresh"));
        hints.push(ActionHint::new("Esc", "Close"));
        hints
    }

    /// The entry index range painted under the fixed title line. Shared by
    /// the painter and mouse hitboxes so clicks land on the visible entry.
    pub(super) fn visible_rows(&self, height: usize) -> std::ops::Range<usize> {
        let count = self.entries.len() + self.incoming.len();
        let available = height.saturating_sub(1);
        let start = self
            .selected
            .saturating_sub(available / 2)
            .min(count.saturating_sub(available));
        start..count.min(start + available)
    }

    /// Move the selection (wheel scroll) when entries are present and idle.
    pub(super) fn move_selection(&mut self, delta: isize) -> bool {
        if self.pending.is_some() || self.confirmation.is_some() {
            return false;
        }
        let count = self.entries.len() + self.incoming.len();
        if count == 0 {
            return false;
        }
        let next = (self.selected as isize + delta).clamp(0, count as isize - 1) as usize;
        if next == self.selected {
            return false;
        }
        self.selected = next;
        if self.board.is_some() {
            self.status.clear();
        }
        true
    }

    /// Select the entry painted on `body_row` (row 0 is the fixed title line)
    /// of a body `height` rows tall.
    pub(super) fn select_row(&mut self, body_row: usize, height: usize) -> bool {
        if self.pending.is_some() || self.confirmation.is_some() || body_row == 0 {
            return false;
        }
        let visible = self.visible_rows(height);
        let index = visible.start.saturating_add(body_row - 1);
        if !visible.contains(&index) || self.selected == index {
            return false;
        }
        self.selected = index;
        if self.board.is_some() {
            self.status.clear();
        }
        true
    }

    pub(super) fn is_selected_row(&self, body_row: usize, height: usize) -> bool {
        self.pending.is_none()
            && self.confirmation.is_none()
            && body_row > 0
            && self.selected_text().is_some()
            && self.visible_rows(height).start + body_row - 1 == self.selected
    }

    pub(super) fn lines(&self, height: usize) -> Vec<Line<'static>> {
        let title = match &self.confirmation {
            Some(Operation::Save(EntryKind::Decision, _)) => {
                "Save this post as a project decision for future agents?"
            }
            Some(Operation::Save(EntryKind::Finding, _)) => {
                "Pin this finding for future agents in this project?"
            }
            Some(Operation::Remove(_)) => "Remove this entry from the project board?",
            None if !self.status.is_empty() => &self.status,
            None if self.entries.is_empty() && self.incoming.is_empty() => {
                "No project notes yet. Pin a finding or decision from a live Fleet post."
            }
            None => "Saved across missions · Live posts stay in this mission until you save one",
        };
        let mut lines = vec![Line::styled(
            title.to_owned(),
            Style::default().fg(palette::TEXT_SECONDARY),
        )];
        for i in self.visible_rows(height) {
            let (kind, body) = if let Some(entry) = self.entries.get(i) {
                (
                    match entry.kind {
                        EntryKind::Decision => "Decision",
                        EntryKind::Finding => "Pinned",
                    },
                    entry.text.as_str(),
                )
            } else {
                let (author, body) = &self.incoming[i - self.entries.len()];
                (author.as_str(), body.as_str())
            };
            let (cursor, color) = if i == self.selected {
                ("›", palette::WHALE_ACTION)
            } else {
                (" ", palette::TEXT_PRIMARY)
            };
            lines.push(Line::styled(
                format!("{cursor} {kind}  {}", label(body)),
                Style::default().fg(color),
            ));
        }
        lines
    }
}

impl FleetMissionsView {
    pub(crate) fn with_profile(mut self, profile: Option<String>) -> Self {
        self.project.profile = profile;
        self
    }

    pub(super) fn change_tab(&mut self, tab: FleetBoardTab) {
        self.tab = tab;
        if tab == FleetBoardTab::Board {
            self.load_latest();
        }
        if tab == FleetBoardTab::Project {
            let live: std::collections::HashSet<_> =
                self.live_board.posts.iter().map(PostId::of).collect();
            self.project.incoming = self
                .filtered_posts()
                .into_iter()
                .rev()
                .filter(|post| live.contains(&PostId::of(post)))
                .map(|p| {
                    (
                        format!("Live @{}", label(&p.author)),
                        p.body.split_whitespace().collect::<Vec<_>>().join(" "),
                    )
                })
                .collect();
            self.project.selected = 0;
            self.project.request(self.workspace.clone(), None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyModifiers;

    #[test]
    fn mouse_selection_and_wheel_use_the_painted_project_rows() {
        let root = tempfile::tempdir().unwrap();
        let mut view = pinning_view(root.path(), &["a live finding", "another finding"]);
        view.poll();
        let height = 8;
        let rows = view.visible_rows(height);
        assert!(rows.contains(&0));
        assert_eq!(view.selected, 1);
        assert!(view.move_selection(1));
        assert_eq!(view.selected, 2);
        assert!(view.move_selection(-5));
        assert_eq!(view.selected, 0);
        assert!(
            !view.select_row(0, height),
            "the title line selects nothing"
        );
        assert!(view.select_row(2, height), "row 2 is the second entry");
        assert_eq!(view.selected, 1);
        assert!(!view.select_row(2, height), "already selected");
        assert!(view.select_row(1, height));
        assert_eq!(view.selected, 0);
        assert!(!view.select_row(99, height));
    }

    #[test]
    fn empty_board_allows_switching_and_pending_save_keeps_the_receipt_visible() {
        let mut view = Project::default();
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        for code in [
            KeyCode::Left,
            KeyCode::Right,
            KeyCode::Tab,
            KeyCode::BackTab,
        ] {
            assert!(view.handle(key(code), Path::new(".")).is_none());
        }
        view.saving = true;
        assert!(matches!(
            view.handle(key(KeyCode::Esc), Path::new(".")),
            Some(ViewAction::None)
        ));
    }

    fn pinning_view(root: &Path, posts: &[&str]) -> Project {
        let project = root.join("project");
        std::fs::create_dir(&project).unwrap();
        let board = ProjectBoard::open_for_test(&project, &root.join("home")).unwrap();
        board.add(EntryKind::Decision, "Use SQLite").unwrap();
        Project {
            entries: board.list().unwrap(),
            board: Some(board),
            incoming: posts
                .iter()
                .map(|body| ("Live @scout".to_string(), (*body).to_string()))
                .collect(),
            selected: 1,
            ..Project::default()
        }
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn a_post_too_long_to_pin_says_so_before_asking_and_keeps_the_board_usable() {
        let root = tempfile::tempdir().unwrap();
        let long = "x".repeat(4096);
        let mut view = pinning_view(root.path(), &[long.as_str(), "Reproduced on Windows"]);
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        view.handle(key(KeyCode::Char('p')), Path::new("."));
        assert!(view.confirmation.is_none() && view.pending.is_none());
        assert!(view.lines(8)[0].to_string().contains("2048 bytes"));
        assert!(view.lines(8)[1].to_string().contains("Use SQLite"));
        view.handle(key(KeyCode::Down), Path::new("."));
        assert!(!view.lines(8)[0].to_string().contains("2048 bytes"));
        view.handle(key(KeyCode::Char('d')), Path::new("."));
        assert!(matches!(
            view.confirmation.as_ref(),
            Some(Operation::Save(EntryKind::Decision, text)) if text == "Reproduced on Windows"
        ));
    }

    #[cfg(any(unix, windows))]
    #[tokio::test]
    async fn a_refused_save_keeps_the_saved_notes_the_selection_and_the_pin_keys() {
        let root = tempfile::tempdir().unwrap();
        let mut view = pinning_view(root.path(), &["one", "two"]);
        view.selected = 2;
        view.request(
            root.path().join("project"),
            Some(Operation::Save(EntryKind::Finding, "x".repeat(4096))),
        );
        tokio::time::timeout(Duration::from_secs(30), async {
            while !view.poll() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        assert!(view.status.contains("2048 bytes"), "{}", view.status);
        assert_eq!(view.entries.len(), 1);
        assert_eq!(view.selected_text(), Some("two"));
        assert!(view.hints().iter().any(|hint| hint.key == "p"));
        view.handle(
            KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE),
            Path::new("."),
        );
        assert!(view.confirmation.is_some());
    }

    #[test]
    fn removal_requires_confirmation_and_escape_preserves_the_selected_entry() {
        let mut view = Project::default();
        view.entries.push(BoardEntry {
            id: "one".into(),
            kind: EntryKind::Decision,
            text: "Use the local fixture".into(),
            created_at: chrono::Utc::now(),
        });
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        view.handle(key(KeyCode::Char('x')), Path::new("."));
        assert!(matches!(view.confirmation.as_ref(),Some(Operation::Remove(id)) if id=="one"));
        view.handle(key(KeyCode::Esc), Path::new("."));
        assert!(view.confirmation.is_none() && view.pending.is_none());
        assert_eq!(view.selected_text(), Some("Use the local fixture"));
    }
}
