use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use codewhale_engine::tools::subagent::board::{MAX_BOARD_POSTS, normalize_member_key};
use codewhale_engine::tools::subagent::{
    FleetBoardMemberCursor, FleetBoardPost, FleetBoardPostKind, FleetPlan,
};

impl super::App {
    pub(crate) fn receive_fleet_post(&mut self, post: &FleetBoardPost) {
        if let Some(session) = self.current_session_id.as_deref() {
            super::fleet_journal::save(session, post);
        }
        if let Some(notice) = self.fleet_board.apply_live_post(post) {
            self.push_status_toast(notice, super::StatusToastLevel::Info, Some(6_000));
        }
    }
}

fn is_shared(mention: &str) -> bool {
    matches!(mention, "coordinator" | "all")
}

pub(crate) fn calls_the_person(post: &FleetBoardPost) -> bool {
    post.kind != FleetBoardPostKind::System
        && normalize_member_key(&post.author) != "coordinator"
        && post.mentions.iter().any(|mention| is_shared(mention))
}

#[derive(Debug, Clone, Default)]
pub struct LiveFleetBoardState {
    plan_seq: Option<u64>,
    member_seqs: BTreeMap<String, u64>,
    mission: u64,
    started_at_seq: u64,
    started_after_post: u64,
    pending_mission: Option<u64>,
    pending_starts_fleet: bool,
    cleared_through: u64,
    hidden: Option<Box<LiveFleetBoardState>>,
    read_through: Arc<AtomicU64>,
    pub plan: Option<FleetPlan>,
    pub posts: VecDeque<FleetBoardPost>,
    pub members: BTreeMap<String, FleetBoardMemberCursor>,
}

impl LiveFleetBoardState {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.plan.is_none() && self.posts.is_empty() && self.members.is_empty()
    }

    pub(crate) fn mark_read(&self) {
        if let Some(post) = self.posts.back() {
            self.read_through.fetch_max(post.seq, Ordering::Relaxed);
        }
    }

    pub(crate) fn unread_mentions(&self) -> usize {
        let read = self.read_through.load(Ordering::Relaxed);
        self.posts
            .iter()
            .rev()
            .take_while(|post| post.seq > read)
            .filter(|post| calls_the_person(post))
            .count()
    }

    pub fn clear(&mut self) {
        *self = Self {
            cleared_through: self
                .cleared_through
                .max(self.mission)
                .max(self.pending_mission.unwrap_or(0)),
            ..Self::default()
        };
    }

    #[must_use]
    pub(crate) fn needs_fresh_mission(&self, mission: u64) -> bool {
        mission < self.mission || mission <= self.cleared_through
    }

    #[must_use]
    pub(crate) fn mission(&self) -> u64 {
        self.mission
    }

    pub(crate) fn request_mission(&mut self, live_session: bool, waiting: Option<u64>) {
        let now = u64::try_from(chrono::Utc::now().timestamp_millis()).unwrap_or(0);
        let requested = now
            .max(waiting.map_or(0, |id| id.saturating_add(1)))
            .max(self.cleared_through.saturating_add(1))
            .max(self.mission.saturating_add(1))
            .max(self.pending_mission.map_or(0, |id| id.saturating_add(1)));
        self.await_mission(requested, live_session);
    }

    pub(crate) fn await_mission(&mut self, requested: u64, live_session: bool) {
        let mut shown = std::mem::take(self);
        shown.pending_mission = None;
        self.cleared_through = shown.cleared_through;
        self.mission = shown.mission;
        self.pending_mission = Some(requested);
        let hidden = shown.hidden.take();
        self.hidden = live_session.then(|| hidden.unwrap_or_else(|| Box::new(shown)));
    }

    pub(crate) fn mark_pending_starts_fleet(&mut self, starts_fleet: bool) {
        self.pending_starts_fleet = starts_fleet;
    }

    #[must_use]
    pub(crate) fn pending_starts_fleet(&self) -> bool {
        self.pending_mission.is_some() && self.pending_starts_fleet
    }

    pub(crate) fn drop_pending_mission(&mut self, still_queued: Option<u64>) {
        let still_queued = still_queued.filter(|mission| *mission > self.mission);
        if still_queued.is_some() {
            self.pending_mission = still_queued;
        } else if !self.pending_starts_fleet {
            self.withdraw_mission();
        }
    }

    pub(crate) fn withdraw_mission(&mut self) {
        self.pending_mission = None;
        self.pending_starts_fleet = false;
        if let Some(hidden) = self.hidden.take() {
            *self = *hidden;
        }
    }

    pub(crate) fn engine_replaced(&mut self) {
        let empty = Self {
            mission: self.mission,
            cleared_through: self.cleared_through,
            ..Self::default()
        };
        *self = Self {
            pending_mission: self.pending_mission,
            pending_starts_fleet: self.pending_starts_fleet,
            hidden: self.hidden.is_some().then(|| Box::new(empty.clone())),
            ..empty
        };
    }

    #[must_use]
    pub(crate) fn pending_mission(&self) -> Option<u64> {
        self.pending_mission
    }

    pub(crate) fn start_mission(&mut self, seq: u64, mission: u64, after_seq: u64) {
        if mission <= self.mission {
            return;
        }
        let pending = self.pending_mission.filter(|id| *id > mission);
        let mut board = self
            .hidden
            .take()
            .map_or_else(|| std::mem::take(self), |hidden| *hidden);
        board.posts.retain(|post| post.seq > after_seq);
        board.member_seqs.retain(|_, at| *at > seq);
        board
            .members
            .retain(|key, _| board.member_seqs.contains_key(key));
        if board.plan_seq.is_none_or(|at| at < seq) {
            board.plan_seq = Some(seq);
            board.plan = None;
        }
        board.mission = mission;
        board.started_at_seq = seq;
        board.started_after_post = after_seq;
        board.pending_mission = pending;
        board.pending_starts_fleet = false;
        *self = board;
    }

    fn apply_live_post(&mut self, post: &FleetBoardPost) -> Option<String> {
        if !self.insert_post(post.clone()) || !calls_the_person(post) {
            return None;
        }
        let target = post.mentions.iter().find(|mention| is_shared(mention))?;
        Some(format!("/fleet board · #{} · @{target}", post.seq))
    }

    pub fn apply_post(&mut self, post: FleetBoardPost) {
        self.insert_post(post);
    }

    fn insert_post(&mut self, post: FleetBoardPost) -> bool {
        if let Some(hidden) = self.hidden.as_deref_mut() {
            hidden.apply_post(post);
            return false;
        }
        if post.seq <= self.started_after_post {
            return false;
        }
        let Err(index) = self.posts.binary_search_by_key(&post.seq, |p| p.seq) else {
            return false;
        };
        if index == 0 && self.posts.len() == MAX_BOARD_POSTS {
            return false;
        }
        self.posts.insert(index, post);
        if self.posts.len() > MAX_BOARD_POSTS {
            self.posts.pop_front();
        }
        true
    }

    pub(crate) fn apply_plan_at(&mut self, seq: u64, plan: FleetPlan) {
        if let Some(hidden) = self.hidden.as_deref_mut() {
            return hidden.apply_plan_at(seq, plan);
        }
        if self.plan_seq.is_none_or(|prior| seq > prior) {
            self.plan_seq = Some(seq);
            self.apply_plan(plan);
        }
    }

    pub(crate) fn apply_member_at(&mut self, seq: u64, member: FleetBoardMemberCursor) {
        if let Some(hidden) = self.hidden.as_deref_mut() {
            return hidden.apply_member_at(seq, member);
        }
        let key = normalize_member_key(&member.name);
        if !key.is_empty()
            && seq > self.started_at_seq
            && self.member_seqs.get(&key).is_none_or(|prior| seq > *prior)
        {
            self.member_seqs.insert(key, seq);
            self.apply_member(member);
        }
    }

    pub fn apply_plan(&mut self, plan: FleetPlan) {
        self.plan = Some(plan);
    }

    pub fn apply_member(&mut self, member: FleetBoardMemberCursor) {
        let key = normalize_member_key(&member.name);
        if !key.is_empty() {
            self.members.insert(key, member);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clearing_the_view_keeps_the_mission_floor_after_a_withdrawal_and_restart() {
        let mut view = LiveFleetBoardState::default();
        let previous = u64::MAX - 100;
        view.start_mission(1, previous, 0);
        view.clear();
        view.clear();
        view.request_mission(true, None);
        view.withdraw_mission();
        view.engine_replaced();
        assert_eq!(view.mission(), 0);
        assert!(view.needs_fresh_mission(previous));
        view.request_mission(true, None);
        let next = view.pending_mission().unwrap();
        assert!(next > previous);
        view.start_mission(1, next, 0);
        assert!(!view.needs_fresh_mission(next));
    }

    #[test]
    fn live_fleet_board_orders_retries_and_resets_sequences_between_sessions() {
        use codewhale_engine::tools::subagent::{
            FleetBoardMemberState::{Done, Working},
            FleetBoardPostKind, FleetBoardState,
        };
        let mut source = FleetBoardState::default();
        let mut view = LiveFleetBoardState::default();
        let mut member =
            source.upsert_member_state("reader", None, None, None, None, Working, None);
        view.apply_member_at(5, member.clone());
        member.state = Done;
        view.apply_member_at(8, member.clone());
        member.state = Working;
        view.apply_member_at(6, member.clone());
        assert_eq!(view.members["reader"].state, Done);
        let plan = FleetPlan {
            title: Some("latest".into()),
            ..Default::default()
        };
        view.apply_plan_at(7, plan.clone());
        view.apply_plan_at(2, FleetPlan::default());
        assert_eq!(view.plan, Some(plan));
        let mut post = source.append_post(
            "reader".into(),
            None,
            vec![],
            "report".into(),
            FleetBoardPostKind::Message,
        );
        for seq in [5, 2, 3, 2, 4] {
            post.seq = seq;
            view.apply_post(post.clone());
        }
        assert!(view.posts.iter().map(|p| p.seq).eq(2..=5));
        view.clear();
        assert!(view.is_empty());
        view.apply_member_at(1, member);
        view.apply_plan_at(2, FleetPlan::default());
        assert_eq!(view.members["reader"].state, Working);
        assert!(view.plan.is_some());
    }

    #[test]
    fn a_new_mission_hides_the_last_one_until_its_own_posts_arrive() {
        use codewhale_engine::tools::subagent::{
            FleetBoardMemberState::Working, FleetBoardPostKind, FleetBoardState,
        };
        let mut source = FleetBoardState::default();
        let say = |source: &mut FleetBoardState, name: &str| {
            source.append_post(
                name.into(),
                None,
                vec![],
                format!("from {name}"),
                FleetBoardPostKind::Message,
            )
        };
        let row = |name: &str| {
            FleetBoardState::default()
                .upsert_member_state(name, None, None, None, None, Working, None)
        };
        let mut view = LiveFleetBoardState::default();
        view.apply_post(say(&mut source, "old"));
        view.apply_member_at(1, row("old"));
        view.apply_plan_at(2, FleetPlan::default());
        view.request_mission(true, None);
        let mission = view.pending_mission().unwrap();
        assert!(view.is_empty());

        view.apply_post(say(&mut source, "old"));
        view.apply_member_at(3, row("old"));
        view.apply_plan_at(4, FleetPlan::default());
        view.apply_member_at(6, row("new"));
        view.apply_post(say(&mut source, "new"));
        assert!(view.is_empty());

        view.start_mission(5, mission, 2);
        assert_eq!(view.pending_mission(), None);
        assert!(view.posts.iter().map(|post| post.seq).eq([3]));
        assert!(view.members.keys().eq(["new"]));
        assert!(view.plan.is_none());
        view.apply_plan_at(4, FleetPlan::default());
        assert!(view.plan.is_none());
        view.apply_member_at(3, row("old"));
        assert!(view.members.keys().eq(["new"]));
        view.start_mission(9, mission, 3);
        assert_eq!(view.posts.len(), 1);
    }

    fn post(seq: u64) -> FleetBoardPost {
        FleetBoardPost {
            seq,
            author: "coordinator".into(),
            mentions: Vec::new(),
            channel: None,
            body: format!("post {seq}"),
            kind: codewhale_engine::tools::subagent::FleetBoardPostKind::Message,
            created_at_ms: 1,
        }
    }

    fn mention(seq: u64, target: &str) -> FleetBoardPost {
        FleetBoardPost {
            author: "Private worker".into(),
            mentions: vec![target.into()],
            body: "Private message".into(),
            ..post(seq)
        }
    }

    #[test]
    fn fleet_live_mentions_only_announce_new_visible_posts_and_never_echo_content() {
        let mut view = LiveFleetBoardState::default();
        let mut both = mention(3, "coordinator");
        both.mentions.push("all".into());
        assert_eq!(
            view.apply_live_post(&both).as_deref(),
            Some("/fleet board · #3 · @coordinator")
        );
        assert_eq!(
            view.apply_live_post(&mention(1, "all")).as_deref(),
            Some("/fleet board · #1 · @all")
        );
        assert!(view.apply_live_post(&both).is_none());
        assert!(view.apply_live_post(&mention(2, "peer")).is_none());
        let mut own = mention(4, "all");
        own.author = " @Coordinator ".into();
        assert!(view.apply_live_post(&own).is_none());
        let mut system = mention(5, "coordinator");
        system.kind = FleetBoardPostKind::System;
        assert!(view.apply_live_post(&system).is_none());
        view.apply_post(mention(6, "coordinator"));
        assert!(view.apply_live_post(&mention(6, "coordinator")).is_none());
        assert!(view.posts.iter().map(|p| p.seq).eq(1..=6));
    }

    #[test]
    fn fleet_mention_toast_is_transient_and_a_retry_does_not_renew_it() {
        let workspace = tempfile::tempdir().unwrap();
        let mut app = super::super::App::new(
            crate::tui::test_support::test_tui_options(workspace.path().to_owned()),
            &codewhale_runtime::config::Config::default(),
        );
        let post = mention(7, "all");
        app.receive_fleet_post(&post);
        let toast = app.status_toasts.back().unwrap();
        assert_eq!(toast.level, super::super::StatusToastLevel::Info);
        assert_eq!(toast.ttl_ms, Some(6_000));
        assert_eq!(toast.text, "/fleet board · #7 · @all");
        app.status_toasts.clear();
        app.receive_fleet_post(&post);
        assert!(app.status_toasts.is_empty());
        assert_eq!(app.fleet_board.posts.len(), 1);
    }

    #[test]
    fn fleet_live_mentions_ignore_hidden_stale_and_evicted_posts() {
        let mut view = LiveFleetBoardState::default();
        view.start_mission(1, 1, 4);
        assert!(view.apply_live_post(&mention(4, "all")).is_none());
        view.await_mission(2, true);
        assert!(view.apply_live_post(&mention(5, "all")).is_none());
        view.withdraw_mission();
        assert!(view.apply_live_post(&mention(5, "all")).is_none());
        for seq in 6..6 + MAX_BOARD_POSTS as u64 {
            view.apply_post(post(seq));
        }
        assert!(view.apply_live_post(&mention(5, "all")).is_none());
        assert_eq!(view.posts.len(), MAX_BOARD_POSTS);
        assert_eq!(view.posts.front().unwrap().seq, 6);
        view.engine_replaced();
        assert!(view.apply_live_post(&mention(1, "all")).is_some());
    }

    fn member(name: &str) -> FleetBoardMemberCursor {
        codewhale_engine::tools::subagent::FleetBoardState::default().upsert_member_state(
            name,
            None,
            None,
            None,
            None,
            codewhale_engine::tools::subagent::FleetBoardMemberState::Working,
            None,
        )
    }

    #[test]
    fn turning_fleet_off_before_a_mission_starts_restores_the_running_one() {
        let mut view = LiveFleetBoardState::default();
        view.start_mission(1, 5, 0);
        view.apply_post(post(1));
        view.apply_member_at(2, member("reader"));
        view.apply_plan_at(3, FleetPlan::default());
        view.request_mission(true, None);
        let first = view.pending_mission().unwrap();
        view.apply_post(post(2));
        view.request_mission(true, None);
        assert!(view.pending_mission().unwrap() > first);
        assert!(view.is_empty());
        view.withdraw_mission();
        assert_eq!(view.pending_mission(), None);
        assert!(view.posts.iter().map(|post| post.seq).eq([1, 2]));
        assert!(view.members.keys().eq(["reader"]));
        assert!(view.plan.is_some());
        view.start_mission(9, 5, 2);
        assert_eq!(view.posts.len(), 2);
    }

    #[test]
    fn a_replaced_engine_can_number_posts_from_one_again() {
        let mut view = LiveFleetBoardState::default();
        view.start_mission(1, 5, 40);
        view.apply_post(post(41));
        view.engine_replaced();
        assert!(view.is_empty());
        view.apply_post(post(1));
        assert!(view.posts.iter().map(|post| post.seq).eq([1]));

        view.request_mission(true, None);
        let mission = view.pending_mission().unwrap();
        view.engine_replaced();
        assert_eq!(view.pending_mission(), Some(mission));
        view.apply_post(post(1));
        assert!(view.is_empty());
        view.start_mission(6, mission, 1);
        view.apply_post(post(2));
        assert!(view.posts.iter().map(|post| post.seq).eq([2]));
    }
}
