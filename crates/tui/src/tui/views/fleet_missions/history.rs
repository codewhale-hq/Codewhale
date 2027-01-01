use super::{
    Buffer, KeyCode, KeyEvent, Locale, MessageId, Mission, ModalView, MouseButton, MouseEvent,
    MouseEventKind, Path, PathBuf, Rect, RefCell, ViewAction, label, oneshot, tr,
};
use crate::tui::pager::PagerView;
use codewhale_engine::runtime_threads::{RuntimeThreadStore, manager::RuntimeThreadManagerConfig};
use codewhale_protocol::agent_mail::{AgentMailStatus, MissionMailEvent};

const PAGE_SIZE: usize = 50;

#[derive(Clone, Copy)]
enum Navigation {
    Latest,
    Older,
    Newer,
}

#[derive(Default)]
struct Page {
    older: Option<u64>,
    before: Option<u64>,
    events: Vec<MissionMailEvent>,
}

impl Page {
    fn read(workspace: &Path, run_id: &str, before: Option<u64>) -> anyhow::Result<Self> {
        let runtime_dir = RuntimeThreadManagerConfig::from_task_data_dir(
            codewhale_engine::task_manager::default_tasks_dir(),
        )
        .data_dir;
        let Some(store) = RuntimeThreadStore::open_read_only(runtime_dir)? else {
            return Ok(Self::default());
        };
        let events = store.mission_mail_before(workspace, run_id, before, PAGE_SIZE + 1)?;
        Ok(Self::from_events(events))
    }

    fn from_events(mut events: Vec<MissionMailEvent>) -> Self {
        let older = if events.len() > PAGE_SIZE {
            events.remove(0);
            Some(events[0].sequence)
        } else {
            None
        };
        let before = events
            .last()
            .and_then(|event| event.sequence.checked_add(1));
        Self {
            older,
            before,
            events,
        }
    }

    fn text(&self, locale: Locale) -> String {
        if self.events.is_empty() {
            return tr(locale, MessageId::FleetMailEmpty).into_owned();
        }
        self.events
            .iter()
            .map(|event| {
                let mail = &event.envelope;
                let status = match mail.status {
                    AgentMailStatus::Queued => MessageId::FleetResultQueued,
                    AgentMailStatus::Delivering => MessageId::FleetMailDelivering,
                    AgentMailStatus::Delivered => MessageId::FleetMailDelivered,
                    AgentMailStatus::Read => MessageId::FleetMailRead,
                    AgentMailStatus::Failed => MessageId::SubagentsStatusFailed,
                    AgentMailStatus::Canceled => MessageId::FleetMailCanceled,
                };
                let summary: String = mail
                    .summary
                    .chars()
                    .filter(|ch| *ch == '\n' || !ch.is_control())
                    .collect();
                let relationship = if let Some(request) = &mail.in_reply_to {
                    format!("\n{} ↳ {}", label(&mail.sender.identity), request)
                } else if mail.reply_expires_at.is_some() {
                    format!("\n{}", mail.message_id)
                } else {
                    String::new()
                };
                format!(
                    "{} · {} · {}{}\n{}",
                    event.sequence,
                    label(&mail.sender.display_label),
                    tr(locale, status),
                    relationship,
                    summary
                )
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    }
}

pub(super) struct History {
    workspace: PathBuf,
    run_id: String,
    name: String,
    locale: Locale,
    page: Page,
    newer: Vec<u64>,
    pending: Option<(Navigation, oneshot::Receiver<anyhow::Result<Page>>)>,
    failed: bool,
    arrows: RefCell<Vec<(Rect, KeyCode)>>,
    pub(super) pager: PagerView,
}

impl History {
    pub(super) fn open(workspace: &Path, mission: &Mission, locale: Locale) -> Self {
        let mut pager = PagerView::from_text(&mission.name, "…", 80);
        pager.set_locale(locale);
        let mut view = Self {
            workspace: workspace.to_owned(),
            run_id: mission.id.clone(),
            name: mission.name.clone(),
            locale,
            page: Page::default(),
            newer: Vec::new(),
            pending: None,
            failed: false,
            arrows: RefCell::default(),
            pager,
        };
        view.load(Navigation::Latest, None);
        view
    }

    fn load(&mut self, direction: Navigation, before: Option<u64>) {
        let workspace = self.workspace.clone();
        let run_id = self.run_id.clone();
        let (send, receive) = oneshot::channel();
        tokio::task::spawn_blocking(move || {
            let _ = send.send(Page::read(&workspace, &run_id, before));
        });
        self.pending = Some((direction, receive));
        self.rebuild();
    }

    pub(super) fn handle_key(&mut self, key: KeyEvent) -> ViewAction {
        if self.pending.is_some() {
            return match key.code {
                KeyCode::Esc | KeyCode::Char('q') => ViewAction::Close,
                _ => ViewAction::None,
            };
        }
        if key.modifiers.is_empty() && !self.pager.editing_search() {
            let navigation = match key.code {
                KeyCode::Left => self.page.older.map(|cursor| (Navigation::Older, cursor)),
                KeyCode::Right => self.newer.last().map(|&cursor| (Navigation::Newer, cursor)),
                _ => None,
            };
            if let Some((direction, cursor)) = navigation {
                self.load(direction, Some(cursor));
                return ViewAction::Redraw;
            }
        }
        self.pager.handle_key(key)
    }

    pub(super) fn handle_mouse(&mut self, mouse: MouseEvent) -> ViewAction {
        if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
            let at = ratatui::layout::Position::new(mouse.column, mouse.row);
            let key = self
                .arrows
                .borrow()
                .iter()
                .find_map(|(rect, key)| rect.contains(at).then_some(*key));
            if let Some(key) = key {
                return self.handle_key(KeyEvent::from(key));
            }
        }
        if self.pending.is_some() {
            return ViewAction::None;
        }
        self.pager.handle_mouse(mouse)
    }

    pub(super) fn render(&self, area: Rect, buf: &mut Buffer) {
        self.pager.render(area, buf);
        let mut arrows = self.arrows.borrow_mut();
        arrows.clear();
        let top = Rect { height: 1, ..area }.intersection(buf.area);
        for at in top.positions() {
            let key = match buf[at].symbol() {
                "←" if self.page.older.is_some() => KeyCode::Left,
                "→" if !self.newer.is_empty() => KeyCode::Right,
                _ => continue,
            };
            if arrows.iter().all(|(_, known)| *known != key) {
                let x = at.x.saturating_sub(1);
                arrows.push((Rect::new(x, at.y, 3, 1), key));
            }
        }
    }

    pub(super) fn tick(&mut self) -> ViewAction {
        let Some((direction, pending)) = &mut self.pending else {
            return self.pager.tick();
        };
        let result = match pending.try_recv() {
            Err(oneshot::error::TryRecvError::Empty) => return ViewAction::None,
            Err(error) => Err(error.into()),
            Ok(result) => result,
        };
        self.failed = result.is_err();
        if let Ok(page) = result {
            match direction {
                Navigation::Latest => self.newer.clear(),
                Navigation::Older => self.newer.extend(self.page.before),
                Navigation::Newer => {
                    self.newer.pop();
                }
            }
            self.page = page;
        }
        self.pending = None;
        self.rebuild();
        ViewAction::Redraw
    }

    pub(super) fn set_locale(&mut self, locale: Locale) {
        self.locale = locale;
        self.rebuild();
    }

    fn rebuild(&mut self) {
        let left = if self.page.older.is_some() {
            "← "
        } else {
            ""
        };
        let right = if self.newer.is_empty() { "" } else { " →" };
        let title = format!("{left}#{}{right} · {}", self.newer.len() + 1, self.name);
        let text = if self.pending.is_some() {
            "…".to_owned()
        } else if self.failed {
            tr(self.locale, MessageId::FleetMailLoadFailed).into_owned()
        } else {
            self.page.text(self.locale)
        };
        self.pager = PagerView::from_text(title, &text, 80);
        self.pager.set_locale(self.locale);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{FleetBoardTab, FleetMissionsView, FleetRunStatus};
    use super::*;
    use codewhale_protocol::agent_mail::{
        AGENT_MAIL_SCHEMA_VERSION, AgentMailAddress, AgentMailDeliveryMode, AgentMailEnvelope,
        AgentMailMessageId, AgentMailSender,
    };
    use crossterm::event::KeyModifiers;

    fn event(sequence: u64) -> MissionMailEvent {
        let address = |thread: &str| AgentMailAddress {
            owner_id: "owner".into(),
            workspace_id: "project".into(),
            thread_id: thread.into(),
            thread_only: false,
            task_id: Some(thread.into()),
            session_id: None,
        };
        MissionMailEvent {
            sequence,
            envelope: AgentMailEnvelope {
                schema_version: AGENT_MAIL_SCHEMA_VERSION,
                message_id: AgentMailMessageId::new(),
                source: address("worker"),
                destination: address("coordinator"),
                sender: AgentMailSender {
                    identity: "worker".into(),
                    display_label: "Worker\r".into(),
                },
                summary: format!("Message {sequence}\n\u{7}end"),
                evidence: Vec::new(),
                in_reply_to: None,
                reply_expires_at: None,
                delivery_mode: AgentMailDeliveryMode::QueueOnly,
                trigger_turn: false,
                hop_count: 0,
                status: AgentMailStatus::Read,
                created_at: chrono::Utc::now(),
                delivered_at: None,
                read_at: None,
                attempt_count: 0,
                failure: None,
                delivery_turn_id: None,
            },
        }
    }

    fn page(through: u64) -> Page {
        let start = through.saturating_sub(PAGE_SIZE as u64).max(1);
        Page::from_events((start..=through).map(event).collect())
    }

    #[test]
    fn mission_mail_keeps_attribution_across_history_pages() {
        let mut request = event(1);
        request.envelope.reply_expires_at = Some(chrono::Utc::now());
        let id = request.envelope.message_id.clone();
        let mut answer = event(52);
        answer.envelope.in_reply_to = Some(id.clone());
        let first = Page::from_events(vec![request]).text(Locale::En);
        let second = Page::from_events(vec![answer]).text(Locale::De);
        assert!(first.contains(id.as_str()));
        assert!(second.contains(&format!("worker ↳ {id}")));
    }

    #[test]
    fn fleet_history_lookahead_is_never_shown_twice_or_skipped() {
        for count in [0, 1, 49, 50, 51, 99, 100, 101, 206] {
            let mut rows = Vec::new();
            let mut through = count;
            loop {
                let part = page(through);
                assert!(part.events.len() <= PAGE_SIZE);
                rows.extend(part.events.iter().rev().map(|event| event.sequence));
                let Some(cursor) = part.older else { break };
                assert!(cursor <= through);
                through = cursor - 1;
            }
            assert!(rows.into_iter().eq((1..=count).rev()));
        }
        let single = page(1).text(Locale::En);
        assert!(single.contains("Message 1\nend"));
        assert!(!single.contains('\r'));
        assert_ne!(single, page(1).text(Locale::De));
        assert_eq!(
            page(0).text(Locale::De),
            tr(Locale::De, MessageId::FleetMailEmpty)
        );
    }

    fn finish(view: &mut FleetMissionsView, result: anyhow::Result<Page>) {
        let history = view.history.as_deref_mut().unwrap();
        let (direction, _) = history.pending.take().unwrap();
        let (send, receive) = oneshot::channel();
        assert!(send.send(result).is_ok());
        history.pending = Some((direction, receive));
        assert!(matches!(view.tick(), ViewAction::Redraw));
    }

    fn history(view: &FleetMissionsView) -> &History {
        view.history.as_deref().unwrap()
    }

    #[test]
    fn fleet_history_keys_stay_in_the_pager_until_exit_and_preserve_mission_focus() {
        let _lock = crate::test_support::lock_test_env();
        let workspace = tempfile::tempdir().unwrap();
        let tasks = workspace.path().join("tasks");
        let _tasks = crate::test_support::EnvVarGuard::set("CODEWHALE_TASKS_DIR", &tasks);
        let _root =
            crate::test_support::EnvVarGuard::set("CODEWHALE_RUNTIME_DIR", tasks.join("runtime"));
        assert!(
            Page::read(workspace.path(), "mission-2", None)
                .unwrap()
                .events
                .is_empty()
        );
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _entered = runtime.enter();
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        let mut view = FleetMissionsView::new(
            workspace.path().to_owned(),
            Locale::En,
            Default::default(),
            false,
        );
        view.pending = None;
        view.missions = (1..=2)
            .map(|i| Mission {
                comparison: false,
                id: format!("mission-{i}"),
                name: format!("Mission {i}"),
                status: FleetRunStatus::Completed,
                summary: "Finished".into(),
                tasks: Vec::new(),
            })
            .collect();
        let context = view.input_context_id();
        view.handle_key(key(KeyCode::Down));
        view.handle_key(key(KeyCode::Char('b')));
        assert_ne!(view.input_context_id(), context);
        assert_eq!(history(&view).run_id, "mission-2");
        assert!(matches!(
            view.handle_key(key(KeyCode::Left)),
            ViewAction::None
        ));
        finish(&mut view, Ok(page(105)));
        assert_eq!(history(&view).pager.title(), "← #1 · Mission 2");
        assert_eq!(history(&view).page.older, Some(56));
        assert!(!view.handle_paste("outside search"));
        view.handle_key(key(KeyCode::Char('/')));
        assert!(view.handle_paste("Message 90"));
        view.handle_key(key(KeyCode::Left));
        view.handle_key(key(KeyCode::Right));
        assert!(history(&view).pending.is_none());
        view.handle_key(key(KeyCode::Esc));
        assert!(!history(&view).pager.editing_search());
        view.handle_key(KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT));
        assert!(history(&view).pending.is_none());

        view.handle_key(key(KeyCode::Left));
        finish(&mut view, Ok(page(55)));
        assert_eq!(history(&view).pager.title(), "← #2 → · Mission 2");
        assert_eq!(history(&view).newer, [106]);
        assert_eq!(history(&view).page.older, Some(6));
        view.handle_key(key(KeyCode::Left));
        finish(&mut view, Ok(page(5)));
        assert_eq!(history(&view).newer, [106, 56]);
        assert_eq!(history(&view).pager.title(), "#3 → · Mission 2");
        let area = Rect::new(0, 0, 48, 16);
        let mut buf = Buffer::empty(area);
        view.render(area, &mut buf);
        let screen: String = buf.content.iter().map(|cell| cell.symbol()).collect();
        assert!(screen.contains("Message 1"), "{screen}");
        let arrow = history(&view).arrows.borrow()[0];
        assert_eq!(arrow.1, KeyCode::Right);
        view.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: arrow.0.x + 1,
            row: arrow.0.y,
            modifiers: KeyModifiers::NONE,
        });
        assert!(matches!(
            history(&view).pending,
            Some((Navigation::Newer, _))
        ));
        finish(&mut view, Ok(page(55)));
        view.handle_key(key(KeyCode::Left));
        finish(&mut view, Ok(page(5)));
        assert_eq!(history(&view).newer, [106, 56]);
        view.handle_key(key(KeyCode::Left));
        assert!(history(&view).pending.is_none());
        view.handle_key(key(KeyCode::Right));
        finish(&mut view, Err(anyhow::anyhow!("private path")));
        assert_eq!(history(&view).newer, [106, 56]);
        assert_eq!(
            history(&view).pager.body_text(),
            tr(Locale::En, MessageId::FleetMailLoadFailed)
        );
        view.handle_key(key(KeyCode::Right));
        finish(&mut view, Ok(page(55)));
        assert_eq!(history(&view).newer, [106]);
        view.handle_key(key(KeyCode::Right));
        finish(&mut view, Ok(page(105)));
        view.handle_key(key(KeyCode::Right));
        assert!(history(&view).pending.is_none());
        assert!(history(&view).newer.is_empty());
        view.handle_key(key(KeyCode::Esc));
        assert_eq!(view.input_context_id(), context);
        assert_eq!(view.tab, FleetBoardTab::Missions);
        assert_eq!(view.selected, 1);
        view.handle_key(key(KeyCode::Char('b')));
        assert!(history(&view).pending.is_some());
        view.handle_key(key(KeyCode::Char('q')));
        view.tick();
        assert!(view.history.is_none());
        assert!(matches!(
            view.handle_key(key(KeyCode::Esc)),
            ViewAction::Close
        ));
        drop(_entered);
        drop(runtime);
        assert!(!tasks.exists());
    }
}
