use std::collections::{BTreeMap, VecDeque};

use codewhale_engine::tools::subagent::board::{MAX_BOARD_POSTS, normalize_member_key};
use codewhale_engine::tools::subagent::{FleetBoardMemberCursor, FleetBoardPost, FleetPlan};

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
    pub plan: Option<FleetPlan>,
    pub posts: VecDeque<FleetBoardPost>,
    pub members: BTreeMap<String, FleetBoardMemberCursor>,
}

impl LiveFleetBoardState {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.plan.is_none() && self.posts.is_empty() && self.members.is_empty()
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

    pub fn apply_post(&mut self, post: FleetBoardPost) {
        if let Some(hidden) = self.hidden.as_deref_mut() {
            return hidden.apply_post(post);
        }
        if post.seq <= self.started_after_post {
            return;
        }
        let Err(index) = self.posts.binary_search_by_key(&post.seq, |p| p.seq) else {
            return;
        };
        self.posts.insert(index, post);
        if self.posts.len() > MAX_BOARD_POSTS {
            self.posts.pop_front();
        }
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
