use super::{CoreCalls, HostCohort, Invocation, InvocationGuard, ManagerShared, OwnerRef};
use crate::tools::subagent::{
    ChildActivationContext, ChildActivationRequest, SharedSubAgentManager, dispose_child_activation,
};
use codewhale_agent_contract::worker_profile::ChildActivationIdentity;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio_util::sync::{CancellationToken, DropGuard};

#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct MemberKey {
    owner: OwnerRef,
    cohort: HostCohort,
    generation: u64,
    scope: Option<codewhale_config::EntryRef>,
    hash: String,
    workspace: PathBuf,
    captain: String,
    member: String,
}

impl MemberKey {
    pub(super) fn new(
        shared: &ManagerShared,
        invocation: &Invocation,
        member: &str,
    ) -> Option<Self> {
        let caller = invocation.root_caller.as_ref()?;
        let registry = shared.registry.lock().expect("registry lock");
        let entry = registry.owner(&invocation.owner.plugin_id)?;
        if entry.owner != invocation.owner
            || !entry.live()
            || !codewhale_plugins::builtin::is_bundled_agent_teams_id(
                &entry.owner.plugin_id,
                &entry.plugin_name,
            )
        {
            return None;
        }
        Some(Self {
            owner: invocation.owner.clone(),
            cohort: invocation.cohort.clone(),
            generation: invocation.host_generation,
            scope: invocation.scope.clone(),
            hash: invocation.content_hash.clone(),
            workspace: caller.workspace.clone(),
            captain: invocation
                .thread_id
                .clone()
                .unwrap_or_else(|| caller.session_id.clone()),
            member: member.to_owned(),
        })
    }

    fn belongs_to(&self, owner: &OwnerRef, workspace: &Path, captain: &str) -> bool {
        &self.owner == owner && self.workspace == workspace && self.captain == captain
    }

    pub(super) fn owner(&self) -> &str {
        &self.owner.plugin_id
    }
    pub(super) fn scope(&self) -> Option<&codewhale_config::EntryRef> {
        self.scope.as_ref()
    }
    pub(super) fn hosted_by(&self, cohort: &HostCohort, generation: u64) -> bool {
        self.cohort == *cohort && self.generation == generation
    }
}

struct Run {
    request: Arc<ChildActivationRequest>,
    attachment: Option<u64>,
    invocation: Option<u64>,
    waiters: Vec<u64>,
    cancellation: DropGuard,
    prior: Option<Box<Run>>,
}

type Activation = (SharedSubAgentManager, ChildActivationContext);
pub(in crate::extension_host) type TeamMemberTarget = (
    CancellationToken,
    SharedSubAgentManager,
    ChildActivationContext,
);

pub(in crate::extension_host) struct TeamStopSnapshot {
    entries: Vec<(MemberKey, Activation)>,
}

impl Run {
    fn activation(&self) -> Option<Activation> {
        self.request
            .launched
            .lock()
            .expect("child activation lock")
            .clone()
    }

    fn settle_prior(&mut self) {
        if let Some(prior) = self.prior.take() {
            prior
                .request
                .launched
                .lock()
                .expect("child activation lock")
                .take();
        }
    }

    fn restored(mut self) -> Option<Self> {
        let mut prior = *self.prior.take()?;
        prior.invocation = None;
        Some(prior)
    }
}

#[derive(Default)]
pub(super) struct TeamMembers(Mutex<HashMap<MemberKey, Run>>);

impl TeamMembers {
    pub(super) fn get(&self, key: &MemberKey) -> Option<Activation> {
        self.0
            .lock()
            .expect("team members lock")
            .get(key)?
            .activation()
    }

    pub(super) fn reserve<'a>(
        &'a self,
        key: &MemberKey,
        invocation: &Invocation,
        request: Arc<ChildActivationRequest>,
    ) -> Option<Reservation<'a>> {
        let mut runs = self.0.lock().expect("team members lock");
        if invocation.cancel.is_cancelled() {
            return None;
        }
        match (runs.get(key), &request.continuation) {
            (None, None) => {}
            (Some(current), Some(source)) if current.activation()?.1.identity == *source => {}
            _ => return None,
        }
        let stop = request.cancel.clone();
        let watched = request.clone();
        tokio::spawn(async move {
            stop.cancelled().await;
            let entry = watched
                .launched
                .lock()
                .expect("child activation lock")
                .clone();
            if let Some((manager, context)) = entry {
                let _ = dispose_child_activation(&manager, &context.identity).await;
            }
        });
        let prior = runs.remove(key).map(Box::new);
        runs.insert(
            key.clone(),
            Run {
                attachment: invocation
                    .plugins
                    .as_ref()
                    .and_then(|p| p.caller_selection())
                    .map(|s| s.attachment_id),
                invocation: Some(invocation.id),
                waiters: vec![invocation.id],
                cancellation: request.cancel.clone().drop_guard(),
                request: request.clone(),
                prior,
            },
        );
        Some(Reservation {
            entries: self,
            key: key.clone(),
            request,
            committed: false,
        })
    }

    pub(super) fn retire(&self, key: &MemberKey, identity: &ChildActivationIdentity) {
        let mut runs = self.0.lock().expect("team members lock");
        if runs
            .get(key)
            .and_then(Run::activation)
            .is_some_and(|(_, cx)| cx.identity == *identity)
            && let Some(run) = runs.remove(key)
        {
            run.request
                .launched
                .lock()
                .expect("child activation lock")
                .take();
            run.cancellation.disarm().cancel();
        }
    }

    pub(super) fn revoke(&self, matches: impl Fn(&MemberKey) -> bool) {
        self.0
            .lock()
            .expect("team members lock")
            .retain(|key, _| !matches(key));
    }

    pub(super) fn revoke_attachment(&self, id: u64, exempt: Option<u64>) {
        self.0.lock().expect("team members lock").retain(|_, run| {
            run.attachment != Some(id) || (exempt.is_some() && run.invocation == exempt)
        });
    }

    pub(super) fn watch(&self, key: &MemberKey, id: u64) {
        let mut runs = self.0.lock().expect("team members lock");
        if let Some(run) = runs.get_mut(key)
            && !run.waiters.contains(&id)
        {
            run.waiters.push(id);
        }
    }

    fn stop_targets(
        &self,
        owner: &OwnerRef,
        workspace: &Path,
        captain: &str,
        retain: bool,
    ) -> Vec<(MemberKey, Activation)> {
        let mut runs = self.0.lock().expect("team members lock");
        let keys: Vec<MemberKey> = runs
            .keys()
            .filter(|key| key.belongs_to(owner, workspace, captain))
            .cloned()
            .collect();
        let mut targets = Vec::new();
        for key in keys {
            let Some(mut run) = runs.remove(&key) else {
                continue;
            };
            if let Some(activation) = run.activation() {
                if retain {
                    run.invocation = None;
                }
                targets.push((key.clone(), activation));
                runs.insert(key, run);
            } else if retain && let Some(prior) = run.restored() {
                if let Some(activation) = prior.activation() {
                    targets.push((key.clone(), activation));
                }
                runs.insert(key, prior);
            }
        }
        targets
    }

    fn accept(&self, id: u64) -> Vec<TeamMemberTarget> {
        let mut targets = Vec::new();
        for run in self.0.lock().expect("team members lock").values_mut() {
            let owned = run.invocation == Some(id);
            if owned {
                run.invocation = None;
                run.settle_prior();
            }
            let before = run.waiters.len();
            run.waiters.retain(|waiter| *waiter != id);
            if (owned || run.waiters.len() != before)
                && let Some((manager, child)) = run.activation()
            {
                targets.push((run.request.cancel.clone(), manager, child));
            }
        }
        targets
    }

    pub(super) fn withdraw(&self, id: u64) {
        let mut runs = self.0.lock().expect("team members lock");
        for run in runs.values_mut() {
            run.waiters.retain(|waiter| *waiter != id);
        }
        let owned: Vec<MemberKey> = runs
            .iter()
            .filter(|(_, run)| run.invocation == Some(id))
            .map(|(key, _)| key.clone())
            .collect();
        for key in owned {
            if let Some(prior) = runs.remove(&key).and_then(Run::restored) {
                runs.insert(key, prior);
            }
        }
    }
}

pub(super) struct Reservation<'a> {
    entries: &'a TeamMembers,
    key: MemberKey,
    request: Arc<ChildActivationRequest>,
    committed: bool,
}

impl Reservation<'_> {
    pub(super) fn commit(mut self) -> bool {
        let runs = self.entries.0.lock().expect("team members lock");
        self.committed = runs
            .get(&self.key)
            .is_some_and(|run| Arc::ptr_eq(&run.request, &self.request));
        self.committed
    }
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        let mut runs = self.entries.0.lock().expect("team members lock");
        if runs
            .get(&self.key)
            .is_some_and(|run| Arc::ptr_eq(&run.request, &self.request))
            && let Some(prior) = runs.remove(&self.key).and_then(Run::restored)
        {
            runs.insert(self.key.clone(), prior);
        }
    }
}

impl CoreCalls {
    pub(in crate::extension_host) fn running_team_members(
        &self,
        owner: &OwnerRef,
        workspace: &Path,
        captain: &str,
    ) -> Vec<String> {
        self.team_members
            .0
            .lock()
            .expect("team members lock")
            .iter()
            .filter(|(key, run)| {
                key.belongs_to(owner, workspace, captain)
                    && run
                        .activation()
                        .is_none_or(|(_, context)| context.awaiting_settlement())
            })
            .map(|(key, _)| key.member.clone())
            .collect()
    }

    pub(in crate::extension_host) fn begin_team_stop(
        &self,
        owner: &OwnerRef,
        workspace: &Path,
        captain: &str,
        retain: bool,
    ) -> TeamStopSnapshot {
        TeamStopSnapshot {
            entries: self
                .team_members
                .stop_targets(owner, workspace, captain, retain),
        }
    }

    pub(in crate::extension_host) async fn finish_team_stop(
        &self,
        owner: &OwnerRef,
        workspace: &Path,
        captain: &str,
        retain: bool,
        snapshot: Option<TeamStopSnapshot>,
    ) -> Result<(), String> {
        let mut targets = snapshot.map_or_else(Vec::new, |s| s.entries);
        let mut seen: HashSet<String> = targets
            .iter()
            .map(|(_, (_, context))| context.identity.child_id.clone())
            .collect();
        for (key, activation) in self
            .team_members
            .stop_targets(owner, workspace, captain, retain)
        {
            if seen.insert(activation.1.identity.child_id.clone()) {
                targets.push((key, activation));
            }
        }
        let outcomes = futures_util::future::join_all(targets.into_iter().map(
            |(key, (manager, context))| async move {
                dispose_child_activation(&manager, &context.identity)
                    .await
                    .map_err(|error| error.to_string())?;
                if !retain {
                    self.team_members.retire(&key, &context.identity);
                }
                Ok(())
            },
        ))
        .await;
        outcomes.into_iter().collect()
    }

    pub(in crate::extension_host) fn team_member_id(
        &self,
        owner: &OwnerRef,
        internal_id: &str,
        workspace: &Path,
    ) -> Option<String> {
        let runs = self.team_members.0.lock().expect("team members lock");
        let mut matches = runs.iter().filter(|(key, run)| {
            &key.owner == owner
                && key.workspace == workspace
                && run
                    .activation()
                    .is_some_and(|(_, context)| context.identity.child_id == internal_id)
        });
        let (key, _) = matches.next()?;
        matches.next().is_none().then(|| key.member.clone())
    }
}

pub(super) fn activation_public_id(member: bool, child_id: &str) -> String {
    if member {
        uuid::Uuid::new_v4().to_string()
    } else {
        child_id.to_owned()
    }
}

pub(in crate::extension_host) async fn wait_team_members(
    targets: &[TeamMemberTarget],
) -> Result<usize, String> {
    let count = targets.len();
    let outcomes =
        futures_util::future::join_all(targets.iter().map(|(stop, _, child)| async move {
            tokio::select! {
                biased;
                () = stop.cancelled() => Err("Agent Teams member withdrawn".to_string()),
                result = child.settled() => result.map(|_| ()).map_err(|error| error.to_string()),
            }
        }))
        .await;
    for outcome in outcomes {
        outcome?;
    }
    Ok(count)
}

pub(in crate::extension_host) async fn dispose_team_members(targets: &[TeamMemberTarget]) {
    futures_util::future::join_all(targets.iter().map(|(_, manager, child)| async move {
        let _ = dispose_child_activation(manager, &child.identity).await;
    }))
    .await;
}

impl InvocationGuard {
    pub(in crate::extension_host) fn accept_team_members(&self) -> Vec<TeamMemberTarget> {
        self.core_calls.team_members.accept(self.invocation.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extension_host::core_call::{BrokerContext, DshService};
    use crate::tools::codemode::child_activation_input;
    use serde_json::json;
    use tokio_util::sync::CancellationToken;

    #[tokio::test]
    async fn pending_members_are_scoped_and_cancelled_on_withdrawal_or_owner_revocation() {
        let owner = OwnerRef {
            plugin_id: "builtin/000000000000/agent-teams".into(),
            generation: 1,
            owner_token: "first".into(),
        };
        let key = MemberKey {
            owner: owner.clone(),
            cohort: HostCohort::reviewed(),
            generation: 1,
            scope: None,
            hash: "reviewed".into(),
            workspace: "workspace".into(),
            captain: "thread".into(),
            member: "member".into(),
        };
        let request = || {
            Arc::new(ChildActivationRequest {
                public_child_id: key.member.clone(),
                continuation: None,
                inherit_session_route: true,
                cancel: CancellationToken::new(),
                configuration: Default::default(),
                launched: Mutex::new(None),
            })
        };
        let calls = CoreCalls::default();
        let broker = BrokerContext::detached_for_test(&owner, DshService::Remote);
        let invocation = &broker.invocation;
        let pending = request();
        let reservation = calls
            .team_members
            .reserve(&key, invocation, pending.clone())
            .unwrap();
        assert!(
            calls
                .team_members
                .reserve(&key, invocation, request())
                .is_none()
        );
        assert!(
            calls
                .running_team_members(&owner, &key.workspace, "other")
                .is_empty()
        );
        assert!(
            calls
                .running_team_members(&owner, Path::new("other"), "thread")
                .is_empty()
        );
        let mut other = owner.clone();
        other.owner_token = "different".into();
        assert!(
            calls
                .running_team_members(&other, &key.workspace, "thread")
                .is_empty()
        );
        assert_eq!(
            calls.running_team_members(&owner, &key.workspace, "thread"),
            vec!["member"]
        );
        drop(reservation);
        assert!(pending.cancel.is_cancelled());

        let withdrawn = request();
        assert!(
            calls
                .team_members
                .reserve(&key, invocation, withdrawn.clone())
                .unwrap()
                .commit()
        );
        calls.team_members.withdraw(invocation.id);
        assert!(withdrawn.cancel.is_cancelled());

        let revoked = request();
        assert!(
            calls
                .team_members
                .reserve(&key, invocation, revoked.clone())
                .unwrap()
                .commit()
        );
        calls
            .finish_team_stop(&owner, &key.workspace, "other", false, None)
            .await
            .unwrap();
        assert!(!revoked.cancel.is_cancelled());
        calls.revoke_owner(&owner.plugin_id);
        assert!(revoked.cancel.is_cancelled());
    }

    #[test]
    fn member_launches_never_reuse_a_reserved_activation_identity() {
        let first = activation_public_id(true, "member");
        let replacement = activation_public_id(true, "member");
        assert_ne!(first, "member");
        assert_ne!(first, replacement);
        assert_eq!(activation_public_id(false, "child"), "child");
    }

    #[test]
    fn continuation_gate_requires_an_explicit_source_and_rejects_extra_input() {
        let mut input = json!({"action": "start", "prompt": "check", "fork_context": false});
        assert!(child_activation_input(&input));
        input["resume_from"] = json!("agent_member");
        assert!(!child_activation_input(&input));
        input["fork_context"] = json!(true);
        assert!(child_activation_input(&input));
        input["tools"] = json!(["agent"]);
        assert!(!child_activation_input(&input));
        input.as_object_mut().unwrap().remove("tools");
        input.as_object_mut().unwrap().remove("resume_from");
        assert!(!child_activation_input(&input));
    }

    #[tokio::test]
    async fn wait_survives_sibling_failure_and_retained_stop_survives_withdrawal() {
        let owner = OwnerRef {
            plugin_id: "builtin/000000000000/agent-teams".into(),
            generation: 1,
            owner_token: "first".into(),
        };
        let key = |member: &str| MemberKey {
            owner: owner.clone(),
            cohort: HostCohort::reviewed(),
            generation: 1,
            scope: None,
            hash: "reviewed".into(),
            workspace: "workspace".into(),
            captain: "thread".into(),
            member: member.into(),
        };
        let manager = Arc::new(tokio::sync::RwLock::new(
            crate::tools::subagent::SubAgentManager::new("workspace".into(), 2),
        ));
        let make_run = |member: &str| {
            let (ctx, settle) = ChildActivationContext::for_test(member);
            let req = Arc::new(ChildActivationRequest {
                public_child_id: member.into(),
                continuation: None,
                inherit_session_route: true,
                cancel: CancellationToken::new(),
                configuration: Default::default(),
                launched: Mutex::new(Some((Arc::clone(&manager), ctx))),
            });
            (req, settle)
        };
        let calls = CoreCalls::default();
        let broker = BrokerContext::detached_for_test(&owner, DshService::Remote);
        let invocation = &broker.invocation;
        let k1 = key("piper");
        let k2 = key("iris");
        let (r1, s1) = make_run("piper");
        let (r2, s2) = make_run("iris");
        assert!(
            calls
                .team_members
                .reserve(&k1, invocation, r1.clone())
                .unwrap()
                .commit()
        );
        assert!(
            calls
                .team_members
                .reserve(&k2, invocation, r2.clone())
                .unwrap()
                .commit()
        );

        let snapshot = calls.begin_team_stop(&owner, &k1.workspace, "thread", true);
        assert_eq!(snapshot.entries.len(), 2);
        calls.team_members.withdraw(invocation.id);
        assert!(calls.team_members.get(&k1).is_some());
        assert!(calls.team_members.get(&k2).is_some());
        assert!(!r1.cancel.is_cancelled());
        assert!(!r2.cancel.is_cancelled());

        let broker2 = BrokerContext::detached_for_test(&owner, DshService::Remote);
        let inv2 = &broker2.invocation;
        calls.team_members.watch(&k1, inv2.id);
        calls.team_members.watch(&k2, inv2.id);
        let targets = calls.team_members.accept(inv2.id);
        assert_eq!(targets.len(), 2);

        let waiter = tokio::spawn(async move { wait_team_members(&targets).await });
        s1(Err("piper failed"));
        tokio::task::yield_now().await;
        assert!(!waiter.is_finished());
        s2(Ok(()));
        let outcome = waiter.await.unwrap();
        assert_eq!(outcome.unwrap_err(), "piper failed");
        assert!(calls.team_members.get(&k1).is_some());
        assert!(calls.team_members.get(&k2).is_some());

        let (r3, _s3) = make_run("wren");
        let k3 = key("wren");
        let inv3 = &BrokerContext::detached_for_test(&owner, DshService::Remote).invocation;
        assert!(
            calls
                .team_members
                .reserve(&k3, inv3, r3.clone())
                .unwrap()
                .commit()
        );
        assert_eq!(calls.team_members.accept(inv3.id).len(), 1);
        calls.team_members.withdraw(inv3.id);
        assert!(calls.team_members.get(&k3).is_some());
        assert!(!r3.cancel.is_cancelled());
    }

    #[tokio::test]
    async fn a_failed_or_stopped_continuation_falls_back_to_the_settled_member() {
        let owner = OwnerRef {
            plugin_id: "builtin/000000000000/agent-teams".into(),
            generation: 1,
            owner_token: "first".into(),
        };
        let key = MemberKey {
            owner: owner.clone(),
            cohort: HostCohort::reviewed(),
            generation: 1,
            scope: None,
            hash: "reviewed".into(),
            workspace: "workspace".into(),
            captain: "thread".into(),
            member: "piper".into(),
        };
        let manager = Arc::new(tokio::sync::RwLock::new(
            crate::tools::subagent::SubAgentManager::new("workspace".into(), 2),
        ));
        let launch = |child: &str, source: Option<ChildActivationIdentity>, launched: bool| {
            let (context, _) = ChildActivationContext::for_test(child);
            let identity = context.identity.clone();
            let request = Arc::new(ChildActivationRequest {
                public_child_id: child.into(),
                continuation: source,
                inherit_session_route: true,
                cancel: CancellationToken::new(),
                configuration: Default::default(),
                launched: Mutex::new(launched.then(|| (Arc::clone(&manager), context))),
            });
            (request, identity)
        };
        let calls = CoreCalls::default();
        let first = &BrokerContext::detached_for_test(&owner, DshService::Remote).invocation;
        let (settled, source) = launch("piper-1", None, true);
        assert!(
            calls
                .team_members
                .reserve(&key, first, settled.clone())
                .unwrap()
                .commit()
        );
        assert_eq!(calls.team_members.accept(first.id).len(), 1);
        let current = |calls: &CoreCalls| calls.team_members.get(&key).map(|(_, cx)| cx.identity);

        let failing = &BrokerContext::detached_for_test(&owner, DshService::Remote).invocation;
        let (continued, _) = launch("piper-2", Some(source.clone()), true);
        assert!(
            calls
                .team_members
                .reserve(&key, failing, continued.clone())
                .unwrap()
                .commit()
        );
        calls.team_members.withdraw(failing.id);
        assert_eq!(current(&calls), Some(source.clone()));
        assert!(continued.cancel.is_cancelled());
        assert!(!settled.cancel.is_cancelled());
        assert_eq!(
            calls.running_team_members(&owner, &key.workspace, "thread"),
            vec!["piper"]
        );

        let halted = &BrokerContext::detached_for_test(&owner, DshService::Remote).invocation;
        let (pending, _) = launch("piper-3", Some(source.clone()), false);
        let reservation = calls
            .team_members
            .reserve(&key, halted, pending.clone())
            .unwrap();
        assert!(current(&calls).is_none());
        let snapshot = calls.begin_team_stop(&owner, &key.workspace, "thread", true);
        assert_eq!(snapshot.entries.len(), 1);
        assert_eq!(snapshot.entries[0].1.1.identity, source);
        assert!(pending.cancel.is_cancelled());
        assert!(!reservation.commit());
        calls.team_members.withdraw(halted.id);
        assert_eq!(current(&calls), Some(source.clone()));
        assert!(!settled.cancel.is_cancelled());

        let accepted = &BrokerContext::detached_for_test(&owner, DshService::Remote).invocation;
        let (replacement, next) = launch("piper-4", Some(source.clone()), true);
        assert!(
            calls
                .team_members
                .reserve(&key, accepted, replacement.clone())
                .unwrap()
                .commit()
        );
        assert_eq!(calls.team_members.accept(accepted.id).len(), 1);
        calls.team_members.withdraw(accepted.id);
        assert_eq!(current(&calls), Some(next));
        assert!(settled.launched.lock().unwrap().is_none());
    }
}
