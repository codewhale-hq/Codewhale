use super::*;
use crate::project_board::{EntryKind, ProjectBoard};

const CHAT: &str = "chat-a";

struct Projects {
    a: PathBuf,
    b: PathBuf,
    home: PathBuf,
    manager: SharedSubAgentManager,
    _home: crate::test_support::EnvVarGuard,
    _root: tempfile::TempDir,
}

async fn projects() -> Projects {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().canonicalize().unwrap();
    let (a, b, home) = (root.join("a"), root.join("b"), root.join("home"));
    fs::create_dir_all(a.join(".worktrees/helper")).unwrap();
    fs::create_dir(&b).unwrap();
    let guard = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &home);
    let manager = new_shared_subagent_manager(a.clone(), 8);
    {
        let mut held = manager.write().await;
        for project in [&a, &b] {
            let (canonical, file) =
                codewhale_util::workspace_dir::open_workspace_directory(project).unwrap();
            held.admit_coordination_workspace(project.clone(), canonical, Arc::new(file))
                .unwrap();
        }
    }
    Projects {
        a,
        b,
        home,
        manager,
        _home: guard,
        _root: temporary,
    }
}

impl Projects {
    fn runtime(&self, project: &Path, chat: &str, caller: Option<&str>) -> SubAgentRuntime {
        let mut runtime = super::tests::stub_runtime().with_fleet_coordination(true);
        runtime.context = ToolContext::new(project.to_path_buf()).with_state_namespace(chat);
        runtime.manager = Arc::clone(&self.manager);
        runtime.parent_agent_id = caller.map(str::to_string);
        runtime
    }

    async fn call(&self, runtime: SubAgentRuntime, input: Value) -> Value {
        let context = runtime.context.clone();
        let result = AgentTool::new(Arc::clone(&self.manager), runtime)
            .execute(input, &context)
            .await
            .unwrap();
        serde_json::from_str(&result.content).unwrap()
    }

    async fn read(&self, project: &Path, chat: &str, caller: Option<&str>) -> Value {
        self.call(
            self.runtime(project, chat, caller),
            json!({"action":"read_board","include_status":true}),
        )
        .await
    }

    async fn post(&self, project: &Path, chat: &str, caller: Option<&str>, body: &str) {
        self.call(
            self.runtime(project, chat, caller),
            json!({"action":"post_board","body":body}),
        )
        .await;
    }

    async fn worker(&self, name: &str, execution: &Path, project: &Path, chat: &str) -> String {
        let runtime = self.runtime(project, chat, None);
        let mut held = self.manager.write().await;
        let id = held
            .insert_test_running_direct_child_in_origin(name, execution, project, chat)
            .unwrap();
        let snapshot = held.get_result(&id).unwrap();
        fleet_board::FleetBoardLaunch::new(&runtime, false, format!("brief for {name}"))
            .register(&mut held, &snapshot);
        id
    }

    async fn start(&self, chat: &str, mission: u64) -> bool {
        self.manager
            .write()
            .await
            .start_fleet_mission(chat, mission, None)
    }

    async fn finish(&self, id: &str) {
        let mut held = self.manager.write().await;
        let mut terminal = held.get_result(id).unwrap();
        terminal.status = SubAgentStatus::Completed;
        terminal.result = Some(format!("result of {id}"));
        assert!(
            held.finish_terminal_result(id, terminal, false, false)
                .unwrap()
        );
    }
}

fn notes(payload: &Value) -> Vec<String> {
    payload["project_board"]["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| entry["text"].as_str().unwrap().to_string())
        .collect()
}

fn names(payload: &Value) -> Vec<&str> {
    payload["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|member| member["name"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn missions_share_project_notes_but_no_live_feed_and_projects_share_nothing() {
    let _environment = crate::test_support::lock_test_env();
    let projects = projects().await;
    let (a, b) = (projects.a.clone(), projects.b.clone());
    let saved = ProjectBoard::open(&a, None).unwrap();
    saved.add(EntryKind::Decision, "A uses SQLite").unwrap();
    saved.add(EntryKind::Finding, "A fails on Windows").unwrap();
    ProjectBoard::open(&b, None)
        .unwrap()
        .add(EntryKind::Decision, "B uses files")
        .unwrap();
    let notes_a = ["A fails on Windows", "A uses SQLite"];

    assert!(projects.start(CHAT, 1).await);
    projects
        .call(
            projects.runtime(&a, CHAT, None),
            json!({"action":"plan","title":"first mission plan"}),
        )
        .await;
    let helper = projects
        .worker("helper", &a.join(".worktrees/helper"), &a, CHAT)
        .await;
    projects
        .post(&a, CHAT, Some(&helper), "first mission finding")
        .await;
    let first = projects.read(&a, CHAT, None).await;
    assert!(first.to_string().contains("first mission finding"));
    assert_eq!(notes(&first), notes_a);

    assert!(projects.start(CHAT, 2).await);
    let second = projects.read(&a, CHAT, None).await;
    assert!(!second.to_string().contains("first mission"), "{second}");
    assert!(names(&second).is_empty());
    assert!(second.get("plan").is_none());
    assert_eq!(notes(&second), notes_a);

    let fresh = projects.worker("fresh", &a, &a, CHAT).await;
    let handoff = projects
        .manager
        .read()
        .await
        .fleet_worker_handoff(CHAT, &fresh);
    assert!(handoff.is_none_or(|text| !text.contains("helper") && !text.contains("first mission")));

    assert!(projects.start("chat-b", 3).await);
    projects.post(&b, "chat-b", None, "project B post").await;
    let other = projects.read(&b, "chat-b", None).await;
    assert_eq!(notes(&other), ["B uses files"]);
    assert_eq!(names(&other), ["coordinator"]);
    assert!(!other.to_string().contains("first mission"));
    let sibling = projects.read(&a, "chat-a2", None).await;
    assert_eq!(notes(&sibling), notes_a);
    assert_eq!(sibling["posts"], json!([]));
    let worker_b = projects.worker("reader", &b, &b, "chat-b").await;
    let read_b = projects.read(&b, "chat-b", Some(&worker_b)).await;
    assert_eq!(notes(&read_b), ["B uses files"]);

    let unknown = projects.read(&a, CHAT, Some("agent_unknown")).await;
    assert_eq!(unknown["project_board"]["unavailable"], true);
    assert!(notes(&unknown).is_empty());
}

#[tokio::test]
async fn a_running_worker_from_an_earlier_mission_stays_on_its_own_board() {
    let _environment = crate::test_support::lock_test_env();
    let projects = projects().await;
    let a = projects.a.clone();
    assert!(projects.start(CHAT, 1).await);
    let old = projects.worker("reader", &a, &a, CHAT).await;
    let peer = projects.worker("peer", &a, &a, CHAT).await;
    let (tx, mut events) = mpsc::channel(32);
    assert!(
        projects
            .manager
            .write()
            .await
            .start_fleet_mission(CHAT, 2, Some(&tx))
    );
    let after = match events.try_recv().unwrap() {
        Event::SubAgentMailbox {
            message:
                MailboxMessage::FleetMissionStarted {
                    mission, after_seq, ..
                },
            owner_session_id,
            ..
        } => {
            assert_eq!((mission, owner_session_id.as_str()), (2, CHAT));
            after_seq
        }
        _ => panic!("the board is told about the new mission first"),
    };
    assert!(after > 0);

    let mut runtime = projects.runtime(&a, CHAT, Some(&old));
    runtime.event_tx = Some(tx.clone());
    let receipt = projects
        .call(
            runtime,
            json!({"action":"post_board","body":"@all late finding"}),
        )
        .await;
    assert_eq!(receipt["routed_to"], json!(["peer"]));
    assert!(events.try_recv().is_err());
    let own = projects.read(&a, CHAT, Some(&old)).await;
    assert!(own.to_string().contains("late finding"));
    projects.finish(&old).await;

    let current = projects.read(&a, CHAT, None).await;
    assert_eq!(current["posts"], json!([]));
    assert!(names(&current).is_empty());
    projects.post(&a, CHAT, None, "second mission starts").await;
    let current = projects.read(&a, CHAT, None).await;
    assert_eq!(current["posts"][0]["seq"], after + 1);

    projects.finish(&peer).await;
    assert!(projects.start(CHAT, 3).await);
    assert_eq!(projects.manager.read().await.fleet_boards.len(), 1);
}

#[tokio::test]
async fn repeating_or_continuing_a_mission_keeps_its_board() {
    let _environment = crate::test_support::lock_test_env();
    let projects = projects().await;
    let a = projects.a.clone();
    assert!(!projects.start(CHAT, 0).await);
    assert!(projects.start(CHAT, 5).await);
    projects.post(&a, CHAT, None, "still here").await;
    for earlier in [0, 4, 5] {
        assert!(!projects.start(CHAT, earlier).await);
    }
    let board = projects.read(&a, CHAT, None).await;
    assert_eq!(board["posts"][0]["body"], "still here");
}

#[tokio::test]
async fn a_resumed_worker_joins_the_mission_of_whoever_resumed_it() {
    let _environment = crate::test_support::lock_test_env();
    let projects = projects().await;
    let a = projects.a.clone();
    assert!(projects.start(CHAT, 1).await);
    let lead = projects.worker("lead", &a, &a, CHAT).await;
    let first = projects.worker("first", &a, &a, CHAT).await;
    let second = projects.worker("second", &a, &a, CHAT).await;
    projects.finish(&first).await;
    projects.finish(&second).await;
    assert!(projects.start(CHAT, 2).await);
    for (source, successor, caller) in [
        (&first, "first-again", None),
        (&second, "second-again", Some(lead.as_str())),
    ] {
        let link = FleetBoardLink::of(&projects.runtime(&a, CHAT, caller));
        let mut held = projects.manager.write().await;
        let id = held
            .insert_test_running_direct_child_in_origin(successor, &a, &a, CHAT)
            .unwrap();
        let snapshot = held.get_result(&id).unwrap();
        held.fleet_board_continue_worker(source, &snapshot, &link);
    }
    let current = projects.read(&a, CHAT, None).await;
    assert_eq!(names(&current), ["first"]);
    let earlier = projects.read(&a, CHAT, Some(&lead)).await;
    assert_eq!(names(&earlier).len(), 4, "{earlier}");
    assert_eq!(
        earlier["members"]
            .as_array()
            .unwrap()
            .iter()
            .find(|member| member["name"] == "second")
            .unwrap()["agent_id"],
        "agent_second-again"
    );
}

#[tokio::test]
async fn a_user_follow_up_reaches_the_board_only_for_its_members_or_active_fleet() {
    let _environment = crate::test_support::lock_test_env();
    let projects = projects().await;
    let a = projects.a.clone();
    assert!(projects.start(CHAT, 1).await);
    let old = projects.worker("old", &a, &a, CHAT).await;
    projects.finish(&old).await;
    assert!(projects.start(CHAT, 2).await);
    let send = async |id: &str, text: &str, active: bool| {
        projects
            .manager
            .write()
            .await
            .fleet_board_user_post(CHAT, id, text, active, None);
        projects.read(&a, CHAT, None).await.to_string()
    };
    assert!(
        !send(&old, "earlier question", false)
            .await
            .contains("earlier question")
    );
    assert!(
        send(&old, "join this mission", true)
            .await
            .contains("join this mission")
    );
    let current = projects.worker("current", &a, &a, CHAT).await;
    assert!(
        send(&current, "check the tests", false)
            .await
            .contains("check the tests")
    );
}

#[tokio::test]
async fn missed_mentions_follow_a_worker_resumed_on_the_same_board_only() {
    let _environment = crate::test_support::lock_test_env();
    let projects = projects().await;
    let a = projects.a.clone();
    assert!(projects.start(CHAT, 1).await);
    let lead = projects.worker("lead", &a, &a, CHAT).await;
    let second = projects.worker("second", &a, &a, CHAT).await;
    projects.finish(&second).await;
    projects
        .post(&a, CHAT, Some(&lead), "@second use the new schema")
        .await;
    assert!(projects.start(CHAT, 2).await);
    let held = projects.manager.read().await;
    for (caller, active, carried) in [
        (Some(lead.as_str()), true, true),
        (None, true, false),
        (None, false, true),
    ] {
        let link = FleetBoardLink::of(
            &projects
                .runtime(&a, CHAT, caller)
                .with_fleet_coordination(active),
        );
        let text = held.fleet_board_followup_text(&second, "Continue", &link);
        assert!(text.starts_with("Continue"));
        assert_eq!(
            text.contains("use the new schema"),
            carried,
            "{caller:?} {active}"
        );
    }
}

#[tokio::test]
async fn unreadable_project_notes_are_reported_and_an_empty_board_is_not() {
    let _environment = crate::test_support::lock_test_env();
    let projects = projects().await;
    let a = projects.a.clone();
    let empty = projects.read(&a, CHAT, None).await;
    assert!(empty.get("project_board").is_none(), "{empty}");
    let store = projects.home.join("project-boards");
    if store.exists() {
        fs::remove_dir_all(&store).unwrap();
    }
    fs::create_dir_all(&projects.home).unwrap();
    fs::write(&store, "not a folder").unwrap();
    let blocked = projects.read(&a, CHAT, None).await;
    assert_eq!(
        blocked["project_board"],
        json!({"unavailable": true, "reason": board::PROJECT_NOTES_UNAVAILABLE})
    );
}
