use super::{LAUNCH_CARD_DISSOLVE_MS, LaunchState};

impl LaunchState {
    #[must_use]
    pub fn new(visible: bool, workspace: &std::path::Path) -> Self {
        // The migration notice answers a question you have exactly once:
        // "I have Claude Code, what comes over?". It used to key on
        // `~/.claude/projects` alone, so anyone who keeps Claude Code
        // installed saw it on every single launch forever. It now retires as
        // soon as `/import-claude` has been run — that command always writes
        // its report, so the report is the durable receipt that the question
        // has been answered. Two stats at construction, never on the render
        // path.
        let has_claude_code = std::env::var_os("HOME")
            .as_ref()
            .map(|home| {
                std::path::Path::new(home)
                    .join(".claude")
                    .join("projects")
                    .is_dir()
            })
            .unwrap_or(false);
        let import_already_reviewed = codewhale_config::codewhale_home()
            .map(|home| {
                home.join("imports")
                    .join("claude-import-report.md")
                    .exists()
            })
            .unwrap_or(false);
        let claude_code_detected = has_claude_code && !import_already_reviewed;
        let mut state = Self {
            visible,
            return_to_session: false,
            status: None,
            workspace: workspace.to_path_buf(),
            recent: Vec::new(),
            total_workspace_sessions: 0,
            has_scoped_sessions: false,
            saved_sessions: 0,
            edits_in_place: false,
            recent_loading: false,
            recent_expanded: false,
            composer_focus: true,
            row_hitboxes: Vec::new(),
            hovered_row: None,
            menu_selected: None,
            dissolve_started_ms: None,
            mark_reveal_started_at: None,
            claude_code_detected,
            whats_new: None,
            recent_generation: 0,
            recent_receiver: None,
            deferred_recent_load: None,
        };
        // A hidden launch card never pays for the recent-session scan; the
        // visible card reads it in the background instead of before the
        // first frame (#7907 step 1).
        if visible {
            state.refresh_recent();
        }
        state
    }

    /// Leave home without resetting the conversation, draft, or reveal clock.
    pub fn dismiss(&mut self) {
        self.dissolve_started_ms = None;
        self.visible = false;
        self.return_to_session = false;
        self.row_hitboxes.clear();
        self.menu_selected = None;
        self.hovered_row = None;
    }

    pub(crate) fn leave_for_new_session(&mut self, now_ms: u128, motion_allowed: bool) {
        let handoff = self.visible && self.dissolve_started_ms.is_none() && motion_allowed;
        self.dismiss();
        if handoff {
            self.dissolve_card(now_ms);
        }
    }

    /// Begin the card dissolve once (idempotent). The first keystroke or a
    /// launched command dissolves the launch card.
    pub fn dissolve_card(&mut self, now_ms: u128) {
        if self.dissolve_started_ms.is_none() {
            self.dissolve_started_ms = Some(now_ms);
        }
    }

    /// Bring the card back after a launch flow (the sessions picker) is
    /// left with Esc: every launch path has a way back to the card, so a
    /// dismissed picker never strands the user on an empty stage. The list
    /// comes back with nothing highlighted, and the recent-work list is
    /// re-read so sessions created behind the picker show up.
    pub fn restore_card(&mut self) {
        self.dissolve_started_ms = None;
        self.menu_selected = None;
        self.hovered_row = None;
        self.status = None;
        self.recent_expanded = false;
        self.refresh_recent();
    }

    /// True while the card is still painting — visible and not fully
    /// dissolved. Hitboxes and clicks follow the paint, so a dissolved card
    /// owns no rows.
    #[must_use]
    pub fn card_paintable(&self, now_ms: u128, motion_allowed: bool) -> bool {
        self.visible && self.card_dissolve_progress(now_ms, motion_allowed) < 1.0
    }

    pub(crate) fn session_handoff_active(&self, now_ms: u128, motion_allowed: bool) -> bool {
        !self.visible
            && self.dissolve_started_ms.is_some()
            && self.card_dissolve_progress(now_ms, motion_allowed) < 1.0
    }

    /// How far the card has dissolved, `[0.0 intact ..= 1.0 gone]`. Reduced
    /// motion dissolves instantly: the same drawing at its endpoint.
    #[must_use]
    pub fn card_dissolve_progress(&self, now_ms: u128, motion_allowed: bool) -> f32 {
        match self.dissolve_started_ms {
            None => 0.0,
            Some(_) if !motion_allowed => 1.0,
            Some(started) => {
                let elapsed = now_ms.saturating_sub(started);
                (elapsed as f32 / LAUNCH_CARD_DISSOLVE_MS as f32).clamp(0.0, 1.0)
            }
        }
    }
}
