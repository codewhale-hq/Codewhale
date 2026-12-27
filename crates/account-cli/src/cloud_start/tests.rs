use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;

use codewhale_secrets::InMemoryKeyringStore;
use codewhale_secrets::account::AccountSession;

use super::*;

const ACCOUNT: &str = "acct-123";
const MODEL_KEY: &str = "fixture-model-key-7f3a";
const TASK: &str = "Fix the failing build";
const RUNTIME: &str = "runtime-1";

#[derive(Default)]
struct World {
    computers: Vec<Value>,
    offer: Value,
    environments: Option<Value>,
    created: BTreeMap<String, Value>,
    threads: BTreeMap<String, String>,
    turns: BTreeMap<String, String>,
    open_turn: bool,
    steers: usize,
    keys: Vec<String>,
    credential: bool,
    saved: Option<Vec<&'static str>>,
    saved_unusable: bool,
    thread: Value,
    usage: Value,
    work_lost: bool,
    replies: BTreeMap<&'static str, VecDeque<(u16, Value)>>,
    lost: Vec<&'static str>,
    down: Vec<&'static str>,
    requests: Vec<(&'static str, Value)>,
    cancel_on: Option<(&'static str, CloudStartCancel)>,
    rewritten_on_me: Option<AccountSessionStore>,
}

struct Cloud(Mutex<World>);

fn machine(id: &str, status: &str, region: &str) -> Value {
    json!({
        "id": id,
        "ownerId": ACCOUNT,
        "name": "Pilot",
        "status": status,
        "computeRegion": region,
        "updatedAt": "2026-12-01T00:00:00.000Z",
    })
}

fn offered(region: &str) -> Value {
    json!({ "available": true, "lane": "open", "computeRegion": region })
}

fn label(request: &CloudRequest, body: &Value) -> &'static str {
    let path = request.path.as_str();
    match (request.method, path) {
        (HttpMethod::Get, "/api/me") => "me",
        (HttpMethod::Get, "/api/computers") => "list",
        (HttpMethod::Get, "/api/environments") => "environments",
        (HttpMethod::Get, "/api/account/model-credentials") => "saved",
        (HttpMethod::Post, "/api/computers") => "create",
        (HttpMethod::Post, "/v1/threads") => "converse",
        (HttpMethod::Post, "/api/auth/refresh") => "refresh",
        (HttpMethod::Get, path) if path.ends_with("/usage") => "usage",
        (HttpMethod::Get, path) if path.starts_with("/api/computers/") => "show",
        (HttpMethod::Get, path) if path.starts_with("/v1/threads/") => "thread",
        (HttpMethod::Post, path) if path.ends_with("/start") => "start",
        (HttpMethod::Post, _) => match body["operation"]["kind"].as_str() {
            None => "bind",
            Some("read") => "read",
            Some("inspect") => "inspect",
            Some("key") => "key",
            Some("turn") => "turn",
            Some("steer") => "steer",
            other => panic!("unexpected operation {other:?}"),
        },
        other => panic!("unexpected request {other:?}"),
    }
}

impl World {
    fn respond(&mut self, label: &'static str, path: &str, body: &Value) -> (u16, Value) {
        if let Some(reply) = self
            .replies
            .get_mut(label)
            .and_then(std::collections::VecDeque::pop_front)
        {
            return reply;
        }
        let computer = body["computerId"].as_str().unwrap_or("").to_string();
        let session = |result: Value| {
            let mut reply = json!({
                "threadId": path.split('/').nth(3), "computerId": computer,
                "runtimeThreadId": RUNTIME, "state": "bound",
            });
            if !result.is_null() {
                reply["result"] = result;
            }
            (200, reply)
        };
        if matches!(
            label,
            "bind" | "read" | "inspect" | "key" | "turn" | "steer"
        ) && !self
            .computers
            .iter()
            .any(|row| row["id"] == computer.as_str() && row["status"] == "running")
        {
            return (409, json!({ "code": "session_computer_unavailable" }));
        }
        match label {
            "me" => (200, json!({ "user": { "id": ACCOUNT } })),
            "list" => (
                200,
                json!({ "computers": self.computers, "computeOffer": self.offer }),
            ),
            "saved" => (
                200,
                json!({
                    "accountId": ACCOUNT, "enabled": self.saved.is_some(),
                    "supportedProviders": self.saved.as_ref().map_or(vec![], |_| vec!["deepseek", "opencode-go"]),
                    "credentials": self.saved.iter().flatten().map(|provider| json!({
                        "id": format!("mcred_{}", "a".repeat(32)), "provider": provider,
                        "status": "active", "credentialRevision": format!("mrev_{}", "b".repeat(32)),
                    })).collect::<Vec<_>>(),
                }),
            ),
            "environments" => self
                .environments
                .clone()
                .map_or((500, json!({})), |listing| (200, listing)),
            "create" => {
                if body["computeRegionOptIn"] != self.offer["computeRegion"] {
                    return (422, json!({ "code": "computer_vm_region_opt_in_required" }));
                }
                let key = body["operationKey"].as_str().unwrap().to_string();
                if !self.created.contains_key(&key) {
                    let id = format!("computer-new-{}", self.created.len() + 1);
                    let row = machine(
                        &id,
                        "suspended",
                        body["computeRegionOptIn"].as_str().unwrap(),
                    );
                    self.computers.push(row.clone());
                    self.created.insert(key.clone(), row);
                }
                (201, json!({ "computer": self.created[&key] }))
            }
            "start" => {
                let id = path.split('/').nth(3).unwrap();
                self.credential = false;
                let row = self
                    .computers
                    .iter_mut()
                    .find(|row| row["id"] == id)
                    .unwrap();
                row["status"] = json!("running");
                let mut reply = json!({ "computer": row, "queued": false, "started": true });
                if self.work_lost {
                    reply["workLost"] = json!(true);
                }
                (200, reply)
            }
            "show" => {
                let id = path.split('/').nth(3).unwrap();
                let row = self.computers.iter().find(|row| row["id"] == id).unwrap();
                (200, json!({ "computer": row }))
            }
            "usage" => (200, self.usage.clone()),
            "thread" => (200, self.thread.clone()),
            "converse" => {
                let key = body["operationKey"].as_str().unwrap().to_string();
                let next = format!("thread-new-{}", self.threads.len() + 1);
                let id = self.threads.entry(key).or_insert(next).clone();
                (
                    201,
                    json!({ "thread": { "id": id, "userId": ACCOUNT, "computerId": computer } }),
                )
            }
            "bind" => session(Value::Null),
            "read" => session(json!({
                "thread": { "id": RUNTIME, "latest_turn_id": "turn-0" },
                "turns": [{ "id": "turn-0", "thread_id": RUNTIME,
                    "status": if self.open_turn { "in_progress" } else { "interrupted" },
                    "effective_provider": "deepseek", "effective_model": "deepseek-flash" }],
            })),
            "inspect" => {
                let state = if self.credential {
                    "configured"
                } else {
                    "missing"
                };
                let ready = |id: &str| {
                    !self.saved_unusable
                        && self.saved.as_ref().is_some_and(|saved| saved.contains(&id))
                };
                let providers: Vec<Value> = ["deepseek", "opencode-go"]
                    .iter()
                    .map(|id| {
                        json!({
                            "id": id,
                            "credentialState": state,
                            "accountCredentialAvailable": ready(id),
                        })
                    })
                    .collect();
                session(json!({ "providers": providers }))
            }
            "steer" if self.open_turn => {
                self.steers += 1;
                session(json!({ "turn": { "id": "turn-0" } }))
            }
            "steer" => (422, json!({ "code": "session_computer_request_invalid" })),
            "key" => {
                self.credential = true;
                session(json!({
                    "provider": body["operation"]["request"]["provider"],
                    "scope": "session", "backend": "memory", "stored": false,
                }))
            }
            "turn" => {
                let provider = body["operation"]["request"]["model_provider"]
                    .as_str()
                    .unwrap();
                let saved = self
                    .saved
                    .as_ref()
                    .is_some_and(|saved| saved.contains(&provider));
                if !self.credential && !saved {
                    return (409, json!({ "code": "saved_model_key_missing" }));
                }
                let key = body["operation"]["request"]["operation_key"]
                    .as_str()
                    .unwrap()
                    .to_string();
                let next = format!("turn-{}", self.turns.len() + 1);
                let id = self.turns.entry(key).or_insert(next).clone();
                session(json!({ "turn": { "id": id, "thread_id": RUNTIME, "status": "queued" } }))
            }
            other => panic!("unanswered {other}"),
        }
    }
}

impl CloudTransport for Cloud {
    fn execute_with_key(&self, request: CloudRequest, key: Option<&str>) -> Result<CloudResponse> {
        if let Some(key) = key {
            self.0.lock().unwrap().keys.push(key.to_owned());
        }
        self.execute(request)
    }

    fn execute(&self, request: CloudRequest) -> Result<CloudResponse> {
        let mut world = self.0.lock().unwrap();
        let body = request
            .body
            .as_ref()
            .map(|body| serde_json::from_slice(body).unwrap())
            .unwrap_or_default();
        let label = label(&request, &body);
        world.requests.push((label, body.clone()));
        if let Some((_, cancel)) = world.cancel_on.take_if(|(on, _)| *on == label) {
            assert_eq!(cancel.cancel(), label != "turn");
        }
        if label == "me"
            && let Some(store) = world.rewritten_on_me.take()
        {
            store.save(session_bundle()).unwrap();
        }
        let gone = || {
            Err(CloudTransportError::new(
                "could not reach the Codewhale service",
                io::Error::other("connection reset"),
            )
            .into())
        };
        if world.down.contains(&label) {
            return gone();
        }
        let (status, body) = world.respond(label, &request.path, &body);
        if let Some(index) = world.lost.iter().position(|lost| *lost == label) {
            world.lost.remove(index);
            return gone();
        }
        Ok(CloudResponse {
            status,
            body: serde_json::to_vec(&body).unwrap(),
            retry_after: None,
        })
    }
}

struct Run {
    cloud: Cloud,
    secrets: Secrets,
    flow: Flow,
    _temp: tempfile::TempDir,
    steps: Vec<CloudStartStep>,
}

fn fresh() -> CloudConversation {
    CloudConversation::New {
        model: CloudModelChoice::default(),
        computer_name: None,
    }
}

fn agreed(covers: CloudComputerUse, computer: Option<&str>) -> Option<CloudRegionConsent> {
    Some(CloudRegionConsent {
        region: ComputeRegion::Us,
        covers,
        computer_id: computer.map(str::to_owned),
    })
}

fn existing() -> CloudConversation {
    CloudConversation::Existing {
        thread_id: "thread-old".into(),
    }
}

fn session_secrets() -> Secrets {
    let secrets = Secrets::new(Arc::new(InMemoryKeyringStore::new()));
    AccountSessionStore::new(secrets.clone(), Some("default"), DEFAULT_API_BASE)
        .save(session_bundle())
        .unwrap();
    secrets
}

fn session_bundle() -> AuthBundle {
    AuthBundle {
        token_type: "Bearer".into(),
        access_token: "access-secret".into(),
        refresh_token: "refresh-secret".into(),
        session: Some(AccountSession {
            id: "session-1".into(),
            provider: "github".into(),
            ..AccountSession::default()
        }),
        user: Some(CloudUser {
            id: ACCOUNT.into(),
            ..CloudUser::default()
        }),
    }
}

impl Run {
    fn new(conversation: CloudConversation, computers: Vec<Value>) -> Self {
        Self::with_key(conversation, computers, Some(MODEL_KEY))
    }

    fn with_key(conversation: CloudConversation, computers: Vec<Value>, key: Option<&str>) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let mut config = ConfigStore::load(Some(temp.path().join("config.toml"))).unwrap();
        config.config.provider = ProviderKind::parse("deepseek").unwrap();
        let settings = config
            .config
            .providers
            .for_provider_mut(config.config.provider);
        settings.api_key = key.map(str::to_owned);
        settings.model = Some("deepseek-flash".into());
        let world = World {
            computers,
            offer: offered("us"),
            thread: json!({
                "thread": { "id": "thread-old", "userId": ACCOUNT, "computerId": "computer-1" },
                "membership": { "revision": 0 },
            }),
            ..World::default()
        };
        let flow = Flow::new(
            config,
            Secrets::new(Arc::new(InMemoryKeyringStore::new())),
            CloudStartRequest {
                pending_create: None,
                task: TASK.into(),
                conversation,
                agreed_region: None,
                agreed_key: None,
            },
        );
        Self {
            cloud: Cloud(Mutex::new(world)),
            secrets: session_secrets(),
            flow,
            _temp: temp,
            steps: Vec::new(),
        }
    }

    fn world(&self) -> std::sync::MutexGuard<'_, World> {
        self.cloud.0.lock().unwrap()
    }

    fn reply(&self, label: &'static str, status: u16, body: Value) {
        self.world()
            .replies
            .entry(label)
            .or_default()
            .push_back((status, body));
    }

    fn until_question(&mut self) -> CloudStartStep {
        for _ in 0..400 {
            let client = CloudClient::new(&self.cloud, &self.secrets, "default", DEFAULT_API_BASE);
            let step = self.flow.advance(&client);
            self.steps.push(step.clone());
            if !matches!(
                step,
                CloudStartStep::Progress(_) | CloudStartStep::Wait { .. }
            ) {
                return step;
            }
        }
        panic!("never settled: {:?}", self.steps.last());
    }

    fn agree(&mut self) -> CloudStartStep {
        loop {
            let step = self.until_question();
            let answer = match &step {
                CloudStartStep::AskRegion(asked) => CloudAnswer::AgreeRegion(asked.region),
                CloudStartStep::AskLostWork(_) => CloudAnswer::ContinueWithoutLostWork,
                CloudStartStep::AskKey(_) => CloudAnswer::UseKey,
                _ => return step,
            };
            self.flow.answer(answer).unwrap();
        }
    }

    fn sent(&mut self) -> CloudSent {
        match self.agree() {
            CloudStartStep::Sent(sent) => sent,
            step => panic!("not sent: {step:?}"),
        }
    }

    fn refused(&mut self) -> CloudRefusal {
        match self.agree() {
            CloudStartStep::Refused(refusal) => {
                assert_eq!(refusal.task, TASK);
                refusal
            }
            step => panic!("not refused: {step:?}"),
        }
    }

    fn count(&self, label: &str) -> usize {
        self.bodies(label).len()
    }

    fn bodies(&self, label: &str) -> Vec<Value> {
        self.world()
            .requests
            .iter()
            .filter(|(sent, _)| *sent == label)
            .map(|(_, body)| body.clone())
            .collect()
    }

    fn questions(&self) -> Vec<&'static str> {
        self.steps
            .iter()
            .filter_map(|step| match step {
                CloudStartStep::AskRegion(_) => Some("region"),
                CloudStartStep::AskLostWork(_) => Some("lost"),
                CloudStartStep::AskKey(_) => Some("key"),
                _ => None,
            })
            .collect()
    }
}

#[test]
fn a_first_task_creates_one_computer_then_connects_the_key_and_sends_once() {
    let mut run = Run::new(fresh(), vec![]);
    let sent = run.sent();
    assert_eq!(sent.thread_id, "thread-new-1");
    assert_eq!(sent.computer.id, "computer-new-1");
    assert_eq!(sent.turn_id.as_deref(), Some("turn-1"));
    assert_eq!(run.questions(), ["region", "key"]);
    let order: Vec<_> = run
        .world()
        .requests
        .iter()
        .map(|(label, _)| *label)
        .collect();
    assert_eq!(
        order,
        [
            "me",
            "saved",
            "list",
            "environments",
            "list",
            "environments",
            "create",
            "start",
            "converse",
            "bind",
            "key",
            "turn"
        ]
    );
    assert_eq!(run.bodies("create")[0]["computeRegionOptIn"], "us");
    assert_eq!(
        run.bodies("start")[0],
        json!({ "computeRegionOptIn": "us" })
    );
    assert_eq!(run.bodies("converse")[0]["title"], TASK);
    let turn = &run.bodies("turn")[0]["operation"]["request"];
    assert_eq!(turn["prompt"], TASK);
    assert_eq!(turn["model_provider"], "deepseek");
    assert_eq!(turn["model"], "deepseek-flash");
    assert_eq!(run.until_question(), CloudStartStep::Sent(sent));
    assert_eq!(run.count("turn"), 1);
}

#[test]
fn an_existing_computer_is_chosen_before_a_new_one() {
    let environment = |id: &str, status: &str, environment: &str| {
        let mut row = machine(id, status, "us");
        row["environment"] = json!({ "id": environment });
        row
    };
    let mut hosted = machine("computer-gone", "suspended", "us");
    hosted["actions"]["start"] = json!({ "allowed": false, "reason": "computer_host_unavailable" });
    for (rows, chosen, starts) in [
        (
            vec![
                machine("computer-off", "suspended", "us"),
                machine("computer-on", "running", "us"),
            ],
            "computer-on",
            0,
        ),
        (
            vec![
                environment("computer-other", "suspended", "env-2"),
                environment("computer-default", "suspended", "env-1"),
            ],
            "computer-default",
            1,
        ),
        (
            vec![
                machine("computer-eu", "suspended", "eu"),
                machine("computer-bye", "pending_deletion", "us"),
                hosted,
            ],
            "computer-new-1",
            1,
        ),
    ] {
        let mut run = Run::new(fresh(), rows);
        run.world().environments = Some(json!({ "defaultEnvironmentId": "env-1" }));
        assert_eq!(run.sent().computer.id, chosen);
        assert_eq!(run.count("start"), starts);
        assert_eq!(run.count("create"), usize::from(chosen == "computer-new-1"));
    }
}

#[test]
fn every_refusal_keeps_the_task_and_sends_nothing() {
    let mut run = Run::new(fresh(), vec![]);
    run.secrets = Secrets::new(Arc::new(InMemoryKeyringStore::new()));
    assert_eq!(run.refused().reason, CloudRefusalReason::SignedOut);
    assert!(run.world().requests.is_empty());

    let mut run = Run::new(fresh(), vec![]);
    run.reply("me", 401, json!({}));
    run.reply("refresh", 401, json!({}));
    assert_eq!(run.refused().reason, CloudRefusalReason::SignedOut);

    let mut run = Run::new(fresh(), vec![]);
    run.world().down.push("me");
    assert_eq!(run.refused().reason, CloudRefusalReason::Unreachable);

    let mut run = Run::new(fresh(), vec![]);
    run.world().down.push("list");
    assert_eq!(run.refused().reason, CloudRefusalReason::Unreachable);

    for offer in [
        Value::Null,
        json!({ "available": false, "reason": "computer_vm_trial_unavailable" }),
        json!({ "available": false, "reason": "something_new" }),
    ] {
        let mut run = Run::new(fresh(), vec![]);
        run.world().offer = offer;
        assert_eq!(run.refused().reason, CloudRefusalReason::NotOpen);
        assert!(run.questions().is_empty());
    }

    let mut run = Run::new(fresh(), vec![]);
    run.reply(
        "list",
        503,
        json!({ "code": "computer_runtime_unavailable" }),
    );
    assert_eq!(run.refused().reason, CloudRefusalReason::NotOpen);

    for (code, reason) in [
        ("computer_plan_required", CloudRefusalReason::NoPlan),
        ("plan_payment_past_due", CloudRefusalReason::PaymentPaused),
        ("allowance_exhausted", CloudRefusalReason::NoHours),
        ("trial_exhausted", CloudRefusalReason::NoHours),
        ("computer_not_invited", CloudRefusalReason::NotOpen),
        ("managed_usage_frozen", CloudRefusalReason::AccountOnHold),
    ] {
        let mut blocked = machine("computer-1", "suspended", "us");
        blocked["actions"]["start"] = json!({ "allowed": false, "reason": code });
        let mut run = Run::new(fresh(), vec![blocked]);
        assert_eq!(run.refused().reason, reason, "listed {code}");
        assert!(run.questions().is_empty(), "{code}");
        assert_eq!(run.count("start"), 0);

        let mut run = Run::new(fresh(), vec![machine("computer-1", "suspended", "us")]);
        run.reply("start", 402, json!({ "error": { "code": code } }));
        assert_eq!(run.refused().reason, reason, "started {code}");
        assert_eq!(run.count("turn"), 0);
    }

    let mut run = Run::new(fresh(), vec![]);
    run.reply(
        "create",
        409,
        json!({ "code": "computer_keep_limit_reached", "details": { "limit": 2 } }),
    );
    let refusal = run.refused();
    assert_eq!(
        refusal.reason,
        CloudRefusalReason::ComputerLimit { limit: Some(2) }
    );
    assert_eq!(run.count("start"), 0);

    let mut run = Run::new(fresh(), vec![machine("computer-1", "suspended", "us")]);
    run.reply(
        "start",
        409,
        json!({ "code": "computer_vm_cleanup_pending" }),
    );
    assert_eq!(run.refused().reason, CloudRefusalReason::StartFailed);

    let mut run = Run::with_key(fresh(), vec![], None);
    let refusal = run.refused();
    assert!(
        matches!(&refusal.reason, CloudRefusalReason::KeyMissing { provider } if provider == "deepseek"),
        "{refusal:?}"
    );
    assert_eq!(run.count("list"), 0);

    let mut run = Run::new(fresh(), vec![]);
    run.flow.task = " \n".into();
    assert!(
        matches!(run.until_question(), CloudStartStep::Refused(refusal) if refusal.reason == CloudRefusalReason::TaskEmpty)
    );
    assert!(run.world().requests.is_empty());
}

#[test]
fn a_refused_start_can_be_tried_again_from_the_same_object() {
    let mut run = Run::new(fresh(), vec![]);
    run.reply("start", 402, json!({ "code": "allowance_exhausted" }));
    assert_eq!(run.refused().reason, CloudRefusalReason::NoHours);
    assert_eq!(run.sent().computer.id, "computer-new-1");
    assert_eq!(run.count("create"), 1);
    assert_eq!(run.world().turns.len(), 1);
}

#[test]
fn consent_for_one_region_never_covers_another() {
    let mut run = Run::new(fresh(), vec![]);
    run.flow.region_consent = Some(CloudRegionConsent {
        region: ComputeRegion::Eu,
        covers: CloudComputerUse::Create,
        computer_id: None,
    });
    let CloudStartStep::AskRegion(asked) = run.until_question() else {
        panic!("not asked");
    };
    assert_eq!(asked.region, ComputeRegion::Us);
    assert_eq!(asked.needed, CloudComputerUse::Create);
    assert_eq!(run.count("create"), 0);
    assert_eq!(
        run.flow.answer(CloudAnswer::AgreeRegion(ComputeRegion::Eu)),
        Err(CloudAnswerError::DifferentRegion)
    );
    assert_eq!(
        run.flow.answer(CloudAnswer::UseKey),
        Err(CloudAnswerError::DifferentQuestion)
    );
    assert_eq!(run.until_question(), CloudStartStep::AskRegion(asked));

    run.world().offer = offered("eu");
    run.flow
        .answer(CloudAnswer::AgreeRegion(ComputeRegion::Us))
        .unwrap();
    let CloudStartStep::AskRegion(moved) = run.until_question() else {
        panic!("not asked again");
    };
    assert_eq!(moved.region, ComputeRegion::Eu);
    assert_eq!(run.count("create"), 0);
    run.flow
        .answer(CloudAnswer::AgreeRegion(ComputeRegion::Eu))
        .unwrap();
    assert_eq!(run.sent().computer.region, ComputeRegion::Eu);
    assert_eq!(
        run.flow.answer(CloudAnswer::UseKey),
        Err(CloudAnswerError::NothingAsked)
    );
}

#[test]
fn a_region_that_moves_during_the_create_asks_again() {
    let mut run = Run::new(fresh(), vec![]);
    run.reply(
        "create",
        422,
        json!({ "code": "computer_vm_region_opt_in_required" }),
    );
    run.sent();
    assert_eq!(run.questions(), ["region", "region", "key"]);
    assert_eq!(run.world().created.len(), 1);
}

#[test]
fn agreement_to_use_a_running_computer_does_not_cover_a_new_one() {
    let mut run = Run::new(fresh(), vec![]);
    run.flow.region_consent = agreed(CloudComputerUse::Running, None);
    assert!(matches!(run.until_question(), CloudStartStep::AskRegion(_)));

    let mut run = Run::new(fresh(), vec![machine("computer-1", "suspended", "us")]);
    run.flow.region_consent = agreed(CloudComputerUse::Create, None);
    run.sent();
    assert_eq!(run.questions(), ["region", "key"]);
}

#[test]
fn a_lost_reply_never_makes_a_second_computer_conversation_or_turn() {
    for label in ["create", "start", "converse", "bind", "key", "turn"] {
        let mut run = Run::new(fresh(), vec![]);
        run.world().lost.push(label);
        run.sent();
        let world = run.world();
        assert_eq!(world.created.len(), 1, "{label}");
        assert_eq!(world.computers.len(), 1, "{label}");
        assert_eq!(world.threads.len(), 1, "{label}");
        assert_eq!(world.turns.len(), 1, "{label}");
    }

    for label in ["create", "converse", "turn"] {
        let mut run = Run::new(fresh(), vec![]);
        run.world().lost.extend([label, label]);
        let refusal = run.refused();
        assert_eq!(refusal.may_have_sent, label == "turn");
        assert_eq!(
            refusal.reason,
            if label == "turn" {
                CloudRefusalReason::SendUnconfirmed
            } else {
                CloudRefusalReason::Unreachable
            }
        );
        run.sent();
        let world = run.world();
        assert_eq!(world.computers.len(), 1, "{label}");
        assert_eq!(world.threads.len(), 1, "{label}");
        assert_eq!(world.turns.len(), 1, "{label}");
    }
}

#[test]
fn stopping_before_the_send_creates_no_turn() {
    for label in ["me", "list", "create", "start", "converse", "bind", "key"] {
        let mut run = Run::new(fresh(), vec![]);
        let cancel = CloudStartCancel(run.flow.gate.clone());
        run.world().cancel_on = Some((label, cancel));
        let CloudStartStep::Cancelled(stopped) = run.agree() else {
            panic!("{label} was not stopped");
        };
        assert_eq!(stopped.task, TASK);
        assert_eq!(run.count("turn"), 0, "{label}");
        assert!(matches!(run.agree(), CloudStartStep::Cancelled(_)));
        assert_eq!(run.count("turn"), 0, "{label}");
    }

    for asked in ["region", "key"] {
        let mut run = Run::new(fresh(), vec![]);
        while run.questions().last() != Some(&asked) {
            if let CloudStartStep::AskRegion(question) = run.until_question()
                && asked != "region"
            {
                run.flow
                    .answer(CloudAnswer::AgreeRegion(question.region))
                    .unwrap();
            }
        }
        run.flow.answer(CloudAnswer::Decline).unwrap();
        assert!(matches!(run.until_question(), CloudStartStep::Cancelled(_)));
        assert_eq!(run.count("converse"), 0);
        assert_eq!(run.count("turn"), 0);
    }
}

#[test]
fn stopping_during_the_send_reports_what_was_sent() {
    let mut run = Run::new(fresh(), vec![]);
    let cancel = CloudStartCancel(run.flow.gate.clone());
    run.world().cancel_on = Some(("turn", cancel.clone()));
    run.sent();
    assert!(!cancel.cancel());
    assert_eq!(run.world().turns.len(), 1);
}

#[test]
fn a_sleeping_conversation_wakes_reconnects_the_key_and_sends_once() {
    let mut run = Run::new(existing(), vec![machine("computer-1", "suspended", "us")]);
    let sent = run.sent();
    assert_eq!(sent.thread_id, "thread-old");
    assert_eq!(run.questions(), ["region", "key"]);
    let order: Vec<_> = run
        .world()
        .requests
        .iter()
        .map(|(label, _)| *label)
        .collect();
    assert_eq!(
        order,
        [
            "me", "thread", "list", "list", "start", "bind", "read", "inspect", "bind", "read",
            "inspect", "key", "turn"
        ]
    );
    assert_eq!(run.count("converse"), 0);

    let mut later = Run::new(existing(), vec![machine("computer-1", "suspended", "us")]);
    later.flow.region_consent = sent.region_consent;
    later.flow.key_consent = sent.key_consent;
    later.sent();
    assert_eq!(later.questions(), ["region", "key"]);
    assert_eq!(later.count("key"), 1);
}

#[test]
fn a_running_conversation_with_a_connected_key_sends_without_asking() {
    let mut run = Run::with_key(
        existing(),
        vec![machine("computer-1", "running", "eu")],
        None,
    );
    run.world().credential = true;
    run.sent();
    assert!(run.questions().is_empty());
    assert_eq!(run.count("key"), 0);
}

#[test]
fn a_computer_that_sleeps_before_the_send_wakes_and_keeps_one_send_key() {
    let mut run = Run::new(fresh(), vec![machine("computer-1", "running", "us")]);
    while run.count("key") == 0 {
        let client = CloudClient::new(&run.cloud, &run.secrets, "default", DEFAULT_API_BASE);
        match run.flow.advance(&client) {
            CloudStartStep::AskRegion(asked) => run
                .flow
                .answer(CloudAnswer::AgreeRegion(asked.region))
                .unwrap(),
            CloudStartStep::AskKey(_) => run.flow.answer(CloudAnswer::UseKey).unwrap(),
            _ => {}
        }
    }
    {
        let mut world = run.world();
        world.computers[0]["status"] = json!("suspended");
        world.credential = false;
    }
    let CloudStartStep::AskRegion(asked) = run.until_question() else {
        panic!("a start needs its own agreement");
    };
    assert_eq!(asked.needed, CloudComputerUse::Start);
    run.flow
        .answer(CloudAnswer::AgreeRegion(asked.region))
        .unwrap();
    run.sent();
    let turns = run.bodies("turn");
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[0], turns[1]);
    assert_eq!(run.count("key"), 2);
    assert_eq!(run.count("converse"), 1);
    assert_eq!(run.world().turns.len(), 1);
}

#[test]
fn lost_earlier_work_is_asked_about_before_anything_is_sent() {
    let asked = |run: &mut Run| {
        run.flow.region_consent = agreed(CloudComputerUse::Start, Some("computer-1"));
        let step = run.until_question();
        assert!(matches!(step, CloudStartStep::AskLostWork(_)), "{step:?}");
        assert_eq!(run.count("bind"), 0);
        assert_eq!(run.count("turn"), 0);
    };

    let mut run = Run::new(existing(), vec![machine("computer-1", "suspended", "us")]);
    run.world().work_lost = true;
    asked(&mut run);
    run.flow.answer(CloudAnswer::Decline).unwrap();
    assert!(matches!(run.agree(), CloudStartStep::Cancelled(_)));
    assert_eq!(run.count("turn"), 0);

    let mut run = Run::new(existing(), vec![machine("computer-1", "suspended", "us")]);
    run.world().lost.push("start");
    run.world().usage =
        json!({ "savedWork": { "lost": { "code": "environment_saved_work_lost" } } });
    asked(&mut run);
    run.steps.clear();
    run.sent();
    assert_eq!(run.questions(), ["lost", "key"]);

    let mut run = Run::new(existing(), vec![machine("computer-1", "creating", "us")]);
    run.world().usage =
        json!({ "savedWork": { "lost": { "code": "environment_saved_work_lost" } } });
    run.reply(
        "show",
        200,
        json!({ "computer": machine("computer-1", "creating", "us") }),
    );
    run.reply(
        "show",
        200,
        json!({ "computer": machine("computer-1", "running", "us") }),
    );
    asked(&mut run);

    let mut run = Run::new(existing(), vec![machine("computer-1", "suspended", "us")]);
    run.world().lost.push("start");
    run.world().down.push("usage");
    run.flow.region_consent = agreed(CloudComputerUse::Start, Some("computer-1"));
    assert_eq!(run.refused().reason, CloudRefusalReason::Unreachable);
    assert_eq!(run.count("turn"), 0);
    run.world().down.clear();
    run.world().usage =
        json!({ "savedWork": { "lost": { "code": "environment_saved_work_lost" } } });
    assert!(matches!(
        run.until_question(),
        CloudStartStep::AskLostWork(_)
    ));
}

#[test]
fn waiting_names_its_reason_and_ends_within_ten_minutes() {
    let mut run = Run::new(fresh(), vec![machine("computer-1", "suspended", "us")]);
    run.reply(
        "start",
        503,
        json!({ "code": "computer_vm_capacity_unavailable", "details": { "retryAfterSeconds": 30 } }),
    );
    run.reply("start", 409, json!({ "code": "computer_vm_preserving" }));
    run.sent();
    let waits: Vec<_> = run
        .steps
        .iter()
        .filter_map(|step| match step {
            CloudStartStep::Wait { reason, after } => Some((*reason, after.as_secs())),
            _ => None,
        })
        .collect();
    assert_eq!(
        waits,
        [
            (CloudWait::Capacity, 30),
            (CloudWait::SavingEarlierWork, 10)
        ]
    );

    let mut run = Run::new(fresh(), vec![machine("computer-1", "creating", "us")]);
    assert_eq!(run.refused().reason, CloudRefusalReason::StartTimedOut);
    let waited: Duration = run
        .steps
        .iter()
        .filter_map(|step| match step {
            CloudStartStep::Wait { after, .. } => Some(*after),
            _ => None,
        })
        .sum();
    assert!(waited <= START_LIMIT);
    assert!(waited > START_LIMIT - Duration::from_secs(5));
    assert_eq!(run.count("start"), 0);

    let mut queued = machine("computer-1", "suspended", "us");
    queued["startQueuedAt"] = json!("2026-12-22T00:00:00.000Z");
    let mut run = Run::new(fresh(), vec![machine("computer-1", "suspended", "us")]);
    run.reply(
        "start",
        202,
        json!({ "computer": queued, "queued": true, "started": false,
            "details": { "code": "cloud_vm_limit_reached", "limit": 1, "retryAfterSeconds": 15 } }),
    );
    run.flow.region_consent = agreed(CloudComputerUse::Start, Some("computer-1"));
    while run.count("start") == 0 {
        let client = CloudClient::new(&run.cloud, &run.secrets, "default", DEFAULT_API_BASE);
        if let CloudStartStep::AskKey(_) = run.flow.advance(&client) {
            run.flow.answer(CloudAnswer::UseKey).unwrap();
        }
    }
    run.world().computers[0] = queued;
    assert_eq!(
        run.refused().reason,
        CloudRefusalReason::ComputerLimit { limit: Some(1) }
    );
    assert_eq!(run.count("start"), 1);
    assert_eq!(run.count("turn"), 0);
}

#[test]
fn a_conversation_that_is_shared_missing_or_someone_elses_is_refused() {
    let refuse = |change: fn(&mut Value), reason: CloudRefusalReason| {
        let mut run = Run::new(existing(), vec![machine("computer-1", "running", "us")]);
        change(&mut run.world().thread);
        assert_eq!(run.refused().reason, reason);
        assert_eq!(run.count("turn"), 0);
    };
    refuse(
        |thread| thread["membership"]["revision"] = json!(2),
        CloudRefusalReason::ConversationShared,
    );
    refuse(
        |thread| thread["thread"]["userId"] = json!("acct-other"),
        CloudRefusalReason::ConversationUnavailable,
    );
    refuse(
        |thread| thread["thread"]["archivedAt"] = json!("2026-12-01T00:00:00.000Z"),
        CloudRefusalReason::ConversationUnavailable,
    );
    refuse(
        |thread| thread["thread"]["computerId"] = json!("computer-none"),
        CloudRefusalReason::ComputerUnavailable,
    );
    let mut run = Run::new(existing(), vec![]);
    run.reply("thread", 404, json!({ "code": "thread_not_found" }));
    assert_eq!(
        run.refused().reason,
        CloudRefusalReason::ConversationUnavailable
    );
}

#[test]
fn a_session_saved_again_by_another_command_does_not_stop_a_start() {
    let mut run = Run::new(fresh(), vec![machine("computer-1", "running", "us")]);
    let store = AccountSessionStore::new(run.secrets.clone(), Some("default"), DEFAULT_API_BASE);
    run.world().rewritten_on_me = Some(store);
    assert!(matches!(run.until_question(), CloudStartStep::AskRegion(_)));
    let asked = run
        .world()
        .requests
        .iter()
        .filter(|(on, _)| *on == "me")
        .count();
    assert_eq!(asked, 2);
}

#[test]
fn a_changed_account_stops_before_the_send() {
    let mut run = Run::new(fresh(), vec![machine("computer-1", "running", "us")]);
    assert!(matches!(run.until_question(), CloudStartStep::AskRegion(_)));
    run.flow
        .answer(CloudAnswer::AgreeRegion(ComputeRegion::Us))
        .unwrap();
    let store = AccountSessionStore::new(run.secrets.clone(), Some("default"), DEFAULT_API_BASE);
    let mut stored = store.load().unwrap().unwrap().bundle;
    stored.user.as_mut().unwrap().id = "acct-other".into();
    store.save(stored).unwrap();
    assert_eq!(run.refused().reason, CloudRefusalReason::AccountChanged);
    assert_eq!(run.count("turn"), 0);
}

#[test]
fn the_key_is_named_for_every_session_and_never_shown_or_saved() {
    let mut run = Run::new(fresh(), vec![]);
    run.sent();
    let asked = run
        .steps
        .iter()
        .find_map(|step| match step {
            CloudStartStep::AskKey(asked) => Some(asked.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(asked.reach, CloudKeyReach::EverySessionUntilComputerStops);
    assert_eq!(asked.provider, "deepseek");
    let holders: Vec<_> = run
        .world()
        .requests
        .iter()
        .filter(|(_, body)| body.to_string().contains(MODEL_KEY))
        .map(|(label, _)| *label)
        .collect();
    assert_eq!(holders, ["key"]);
    assert!(!format!("{:?}", run.steps).contains(MODEL_KEY));
    assert_eq!(std::fs::read_dir(run._temp.path()).unwrap().count(), 0);

    let mut run = Run::new(fresh(), vec![]);
    run.reply(
        "key",
        400,
        json!({ "code": "session_computer_request_invalid", "message": MODEL_KEY }),
    );
    let refusal = run.refused();
    assert!(matches!(
        refusal.reason,
        CloudRefusalReason::KeyNotConnected { .. }
    ));
    assert!(!format!("{refusal:?}").contains(MODEL_KEY));
    assert_eq!(run.count("turn"), 0);
}

#[test]
fn a_key_that_would_be_stored_is_not_accepted() {
    let mut run = Run::new(fresh(), vec![]);
    run.reply(
        "key",
        200,
        json!({ "threadId": "thread-new-1", "computerId": "computer-new-1",
            "runtimeThreadId": RUNTIME, "state": "bound",
            "result": { "provider": "deepseek", "scope": "account", "backend": "disk", "stored": true } }),
    );
    assert!(matches!(
        run.refused().reason,
        CloudRefusalReason::KeyNotConnected { .. }
    ));
    assert_eq!(run.count("turn"), 0);
}

#[test]
fn the_public_operation_moves_to_a_worker_and_hides_its_settings() {
    fn sendable<T: Send>() {}
    sendable::<CloudStart>();
    sendable::<CloudStartStep>();
    sendable::<CloudStartCancel>();
}

fn no_local_key(saved: &[&'static str]) -> Run {
    let run = Run::with_key(fresh(), vec![machine("computer-1", "running", "us")], None);
    run.world().saved = Some(saved.to_vec());
    run
}

#[test]
fn a_key_saved_to_the_account_is_used_before_the_one_on_this_computer() {
    for local in [Some(MODEL_KEY), None] {
        let mut run = Run::with_key(fresh(), vec![machine("computer-1", "running", "us")], local);
        run.world().saved = Some(vec!["deepseek"]);
        let sent = run.sent();
        assert_eq!(sent.route.provider, "deepseek");
        assert_eq!(run.questions(), ["region"]);
        assert_eq!(run.count("key"), 0);
        assert_eq!(run.count("inspect"), 1);
    }
}

#[test]
fn saved_keys_that_are_off_or_unreadable_fall_back_to_this_computer_without_an_error() {
    type Setup = fn(&Run);
    let off: Setup = |_| {};
    let broken: Setup = |run| run.reply("saved", 503, json!({ "code": "unavailable" }));
    let missing: Setup = |run| run.reply("saved", 404, json!({}));
    let someone_else: Setup = |run| {
        run.reply(
            "saved",
            200,
            json!({ "accountId": "acct-999", "enabled": true, "supportedProviders": ["deepseek"],
                "credentials": [{ "id": format!("mcred_{}", "a".repeat(32)), "provider": "deepseek",
                    "status": "active", "credentialRevision": format!("mrev_{}", "b".repeat(32)) }] }),
        );
    };
    for setup in [off, broken, missing, someone_else] {
        let mut run = Run::new(fresh(), vec![machine("computer-1", "running", "us")]);
        setup(&run);
        run.sent();
        assert_eq!(run.questions(), ["region", "key"]);
        assert_eq!(run.count("key"), 1);
    }
}

#[test]
fn a_saved_key_the_computer_cannot_use_falls_back_to_this_computer_after_asking() {
    let mut run = Run::new(fresh(), vec![machine("computer-1", "running", "us")]);
    run.world().saved = Some(vec!["deepseek"]);
    run.world().saved_unusable = true;
    run.sent();
    assert_eq!(run.questions(), ["region", "key"]);
    assert_eq!(run.count("key"), 1);
}

#[test]
fn a_person_with_only_an_account_key_sends_with_that_provider() {
    let mut run = no_local_key(&["opencode-go"]);
    let sent = run.sent();
    assert_eq!(sent.route.provider, "opencode-go");
    assert!(!sent.route.model.is_empty());
    assert_eq!(run.questions(), ["region", "key"]);
    assert!(run.steps.iter().any(|step| matches!(
        step, CloudStartStep::AskKey(asked) if asked.saved && asked.provider == "opencode-go"
    )));
    assert_eq!(run.bodies("converse")[0]["modelProvider"], "opencode-go");
    assert_eq!(run.count("key"), 0);
}

#[test]
fn a_provider_that_was_asked_for_is_never_swapped_for_another() {
    let mut run = no_local_key(&["opencode-go"]);
    run.flow.overrides.provider = ProviderKind::parse("deepseek");
    let refusal = run.refused();
    assert_eq!(
        refusal.reason,
        CloudRefusalReason::KeyMissing {
            provider: "deepseek".into()
        }
    );
    assert_eq!(run.count("create") + run.count("converse"), 0);
}

#[test]
fn an_opencode_go_key_on_this_computer_is_asked_about_and_sent_to_its_own_address() {
    let mut run = no_local_key(&[]);
    run.world().saved = None;
    run.flow.overrides.provider = ProviderKind::parse("opencode-go");
    run.flow.secrets.set("opencode-go", MODEL_KEY).unwrap();
    let sent = run.sent();
    assert_eq!(sent.route.provider, "opencode-go");
    let key = &run.bodies("key")[0]["operation"]["request"];
    assert_eq!(key["provider"], "opencode-go");
    assert_eq!(
        key["expectedBaseUrl"]
            .as_str()
            .unwrap()
            .trim_end_matches('/'),
        "https://opencode.ai/zen/go/v1"
    );
}

#[test]
fn a_limited_sign_in_is_refused_before_anything_is_asked() {
    let mut run = Run::new(fresh(), vec![machine("computer-1", "running", "us")]);
    run.reply("me", 403, json!({ "code": "device_scope_denied" }));
    assert_eq!(
        run.refused().reason,
        CloudRefusalReason::SignInLimited { enrolled: true }
    );
    let mut run = Run::new(fresh(), vec![machine("computer-1", "running", "us")]);
    run.reply("list", 403, json!({ "code": "device_scope_denied" }));
    assert_eq!(
        run.refused().reason,
        CloudRefusalReason::SignInLimited { enrolled: true }
    );
    assert!(run.questions().is_empty());
}

#[cfg(debug_assertions)]
#[test]
fn borrowed_provider_keys_are_read_only_and_never_hold_the_account() {
    let home = tempfile::tempdir().unwrap();
    let store = codewhale_secrets::FileKeyringStore::new(home.path().join("secrets/secrets.json"));
    let writable = Secrets::new(Arc::new(store));
    writable.set("opencode-go", "borrowed-key").unwrap();
    AccountSessionStore::new(writable, Some("default"), DEFAULT_API_BASE)
        .save(session_bundle())
        .unwrap();
    let before = std::fs::read(home.path().join("secrets/secrets.json")).unwrap();
    let borrowed = borrowed_provider_secrets(Some(home.path().into())).unwrap();
    assert_eq!(
        borrowed.get("opencode-go").unwrap().as_deref(),
        Some("borrowed-key")
    );
    assert!(borrowed.set("opencode-go", "other").is_err());
    assert!(borrowed.delete("opencode-go").is_err());
    assert_eq!(
        std::fs::read(home.path().join("secrets/secrets.json")).unwrap(),
        before
    );
    assert!(borrowed_provider_secrets(None).is_none());
    assert!(borrowed_provider_secrets(Some("".into())).is_none());

    let mut run = Run::with_key(fresh(), vec![machine("computer-1", "running", "us")], None);
    run.flow.secrets = borrowed;
    run.flow.overrides.provider = ProviderKind::parse("opencode-go");
    run.secrets = Secrets::new(Arc::new(InMemoryKeyringStore::new()));
    assert_eq!(run.refused().reason, CloudRefusalReason::SignedOut);
    assert_eq!(run.count("me"), 0);
}

fn asks_region(run: &mut Run) -> CloudRegionQuestion {
    match run.until_question() {
        CloudStartStep::AskRegion(asked) => asked,
        step => panic!("no region question: {step:?}"),
    }
}

fn yes(run: &mut Run) {
    let answer = match run.until_question() {
        CloudStartStep::AskRegion(asked) => CloudAnswer::AgreeRegion(asked.region),
        CloudStartStep::AskKey(_) => CloudAnswer::UseKey,
        step => panic!("nothing to agree to: {step:?}"),
    };
    run.flow.answer(answer).unwrap();
}

fn step(run: &mut Run) -> CloudStartStep {
    let client = CloudClient::new(&run.cloud, &run.secrets, "default", DEFAULT_API_BASE);
    let step = run.flow.advance(&client);
    run.steps.push(step.clone());
    step
}

#[test]
fn an_open_turn_after_a_wake_takes_the_message_and_an_interrupted_one_gets_a_new_turn() {
    for open in [true, false] {
        let mut run = Run::new(existing(), vec![machine("computer-1", "suspended", "us")]);
        run.world().open_turn = open;
        let sent = run.sent();
        assert_eq!(sent.thread_id, "thread-old");
        assert_eq!(run.count("start"), 1);
        assert_eq!(run.count("steer"), usize::from(open));
        assert_eq!(run.count("turn"), usize::from(!open));
        assert_eq!(run.count("create") + run.count("converse"), 0);
        if open {
            assert_eq!(sent.turn_id.as_deref(), Some("turn-0"));
            assert_eq!(
                run.bodies("steer")[0]["operation"]["request"],
                json!({ "turnId": "turn-0", "prompt": TASK })
            );
        }
    }
}

#[test]
fn a_turn_that_ends_before_the_message_arrives_becomes_a_new_turn() {
    let mut run = Run::new(existing(), vec![machine("computer-1", "running", "us")]);
    run.world().open_turn = true;
    run.reply(
        "steer",
        422,
        json!({ "code": "session_computer_request_invalid" }),
    );
    run.sent();
    assert_eq!((run.count("steer"), run.count("turn")), (1, 1));

    let mut run = Run::new(existing(), vec![machine("computer-1", "running", "us")]);
    run.world().open_turn = true;
    run.world().lost.push("steer");
    run.sent();
    assert_eq!((run.count("steer"), run.count("turn")), (2, 0));
    let keys = run.world().keys.clone();
    assert!(keys.len() == 2 && keys[0] == keys[1], "{keys:?}");

    let mut run = Run::new(existing(), vec![machine("computer-1", "running", "us")]);
    run.world().open_turn = true;
    run.world().lost.extend(["steer", "steer"]);
    let refusal = run.refused();
    assert_eq!(refusal.reason, CloudRefusalReason::SendUnconfirmed);
    assert!(refusal.may_have_sent);
    assert_eq!(run.count("turn"), 0);
}

#[test]
fn the_key_question_comes_before_the_computer_starts() {
    let mut run = Run::new(fresh(), vec![machine("computer-1", "suspended", "us")]);
    yes(&mut run);
    assert!(matches!(run.until_question(), CloudStartStep::AskKey(_)));
    assert_eq!(run.count("start"), 0);
    run.flow.answer(CloudAnswer::Decline).unwrap();
    let CloudStartStep::Cancelled(stopped) = run.until_question() else {
        panic!("not cancelled");
    };
    assert_eq!(stopped.power, CloudPower::Asleep);
    assert_eq!(run.count("start"), 0);

    let mut run = Run::new(existing(), vec![machine("computer-1", "suspended", "us")]);
    run.world().thread["thread"]["modelProvider"] = json!("deepseek");
    run.world().saved = Some(vec![]);
    yes(&mut run);
    assert!(matches!(run.until_question(), CloudStartStep::AskKey(_)));
    assert_eq!(run.count("start"), 0);
    run.sent();
    assert_eq!(run.questions().iter().filter(|q| **q == "key").count(), 2);
    assert_eq!(run.count("key"), 1);
}

#[test]
fn stopping_after_a_start_names_the_computer_and_its_power() {
    for (label, power) in [
        ("start", CloudPower::Starting),
        ("converse", CloudPower::On),
        ("bind", CloudPower::On),
        ("key", CloudPower::On),
    ] {
        let mut run = Run::new(fresh(), vec![machine("computer-1", "suspended", "us")]);
        let cancel = CloudStartCancel(run.flow.gate.clone());
        run.world().cancel_on = Some((label, cancel));
        let CloudStartStep::Cancelled(stopped) = run.agree() else {
            panic!("{label} was not stopped");
        };
        assert_eq!(stopped.computer.unwrap().id, "computer-1", "{label}");
        if label == "start" {
            assert_ne!(stopped.power, CloudPower::Asleep);
        } else {
            assert_eq!(stopped.power, power, "{label}");
        }
    }
    let mut run = Run::new(fresh(), vec![machine("computer-1", "suspended", "us")]);
    run.reply("start", 402, json!({ "code": "allowance_exhausted" }));
    assert_eq!(run.refused().power, CloudPower::Asleep);
}

#[test]
fn the_conversation_and_a_starting_computer_are_known_before_the_send() {
    let mut run = Run::new(fresh(), vec![machine("computer-1", "suspended", "us")]);
    yes(&mut run);
    yes(&mut run);
    while step(&mut run) != CloudStartStep::Progress(CloudStartProgress::Starting) {}
    assert_eq!(run.count("start"), 0);
    let state = run.flow.state();
    assert_eq!(state.power, CloudPower::Starting);
    assert_eq!(state.computer.unwrap().id, "computer-1");
    while step(&mut run) != CloudStartStep::Progress(CloudStartProgress::Sending) {}
    assert_eq!(run.count("turn"), 0);
    let state = run.flow.state();
    assert_eq!(state.power, CloudPower::On);
    assert_eq!(state.thread_id.as_deref(), Some("thread-new-1"));
}

#[test]
fn a_yes_for_one_computer_never_starts_another() {
    let mut run = Run::new(
        fresh(),
        vec![
            machine("computer-1", "suspended", "us"),
            machine("computer-2", "pending_deletion", "us"),
        ],
    );
    assert_eq!(asks_region(&mut run).computer.unwrap().id, "computer-1");
    run.flow
        .answer(CloudAnswer::AgreeRegion(ComputeRegion::Us))
        .unwrap();
    {
        let mut world = run.world();
        world.computers[0]["status"] = json!("pending_deletion");
        world.computers[1]["status"] = json!("suspended");
    }
    let asked = asks_region(&mut run);
    assert_eq!(asked.computer.unwrap().id, "computer-2");
    assert_eq!(run.count("start"), 0);
}

#[test]
fn a_yes_to_create_covers_only_the_computer_that_was_created() {
    let mut run = Run::new(fresh(), vec![]);
    assert_eq!(asks_region(&mut run).needed, CloudComputerUse::Create);
    run.flow
        .answer(CloudAnswer::AgreeRegion(ComputeRegion::Us))
        .unwrap();
    run.world()
        .computers
        .push(machine("computer-other", "suspended", "us"));
    let asked = asks_region(&mut run);
    assert_eq!(asked.needed, CloudComputerUse::Start);
    assert_eq!(asked.computer.unwrap().id, "computer-other");
    assert_eq!(run.count("create") + run.count("start"), 0);
}

#[test]
fn a_computer_that_sleeps_again_while_starting_is_asked_about_again() {
    let mut run = Run::new(fresh(), vec![machine("computer-1", "suspended", "us")]);
    run.reply("start", 409, json!({ "code": "computer_vm_start_pending" }));
    yes(&mut run);
    yes(&mut run);
    assert_eq!(asks_region(&mut run).needed, CloudComputerUse::Start);
    assert_eq!(run.count("start"), 1);
    yes(&mut run);
    assert!(matches!(run.until_question(), CloudStartStep::AskKey(_)));
    assert_eq!(run.count("start"), 1);
    run.sent();
    assert_eq!(run.count("start"), 2);
}

#[test]
fn a_reconnect_after_a_used_start_asks_again() {
    let mut run = Run::new(existing(), vec![machine("computer-1", "suspended", "us")]);
    yes(&mut run);
    while run.count("start") == 0 {
        step(&mut run);
    }
    run.world().computers[0]["status"] = json!("suspended");
    let asked = asks_region(&mut run);
    assert_eq!(asked.needed, CloudComputerUse::Start);
    assert_eq!(run.count("start"), 1);
    assert_eq!(run.count("turn"), 0);
}

#[test]
fn a_refusal_clears_the_yes_to_start_and_to_create() {
    let mut run = Run::new(fresh(), vec![machine("computer-1", "suspended", "us")]);
    run.reply("start", 402, json!({ "code": "allowance_exhausted" }));
    run.refused();
    assert_eq!(asks_region(&mut run).needed, CloudComputerUse::Start);
    assert_eq!(run.count("start"), 1);

    let mut run = Run::new(fresh(), vec![]);
    run.reply("create", 402, json!({ "code": "computer_plan_required" }));
    run.refused();
    assert_eq!(asks_region(&mut run).needed, CloudComputerUse::Create);
    assert_eq!(run.count("create"), 1);
}

#[test]
fn a_failed_check_of_saved_keys_is_not_called_a_missing_key() {
    let rows = || vec![machine("computer-1", "running", "us")];
    let mut run = Run::with_key(fresh(), rows(), None);
    run.reply("saved", 503, json!({ "code": "unavailable" }));
    assert_eq!(run.refused().reason, CloudRefusalReason::KeysUnchecked);
    let mut run = Run::with_key(fresh(), rows(), None);
    run.flow.overrides.provider = ProviderKind::parse("deepseek");
    run.reply("saved", 503, json!({ "code": "unavailable" }));
    assert_eq!(run.refused().reason, CloudRefusalReason::KeysUnchecked);
    let mut run = Run::with_key(fresh(), rows(), None);
    assert!(matches!(
        run.refused().reason,
        CloudRefusalReason::KeyMissing { .. }
    ));
}

#[test]
fn an_opencode_go_key_that_cannot_run_the_model_has_its_own_reason() {
    let mut run = Run::new(fresh(), vec![machine("computer-1", "running", "us")]);
    run.reply(
        "turn",
        409,
        json!({ "code": "session_computer_go_unavailable" }),
    );
    let refusal = run.refused();
    assert_eq!(refusal.reason, CloudRefusalReason::GoUnavailable);
    assert!(!refusal.may_have_sent);
}

#[test]
fn one_other_key_is_offered_by_name_and_several_need_a_choice() {
    let mut run = no_local_key(&[]);
    run.flow.secrets.set("opencode-go", MODEL_KEY).unwrap();
    yes(&mut run);
    let CloudStartStep::AskKey(asked) = run.until_question() else {
        panic!("the other key was not offered");
    };
    assert_eq!(
        (asked.provider.as_str(), asked.saved),
        ("opencode-go", false)
    );
    assert_eq!(run.sent().route.provider, "opencode-go");
    assert_eq!(run.count("key"), 1);

    let mut run = no_local_key(&["opencode-go"]);
    run.flow.secrets.set("openrouter", MODEL_KEY).unwrap();
    let CloudRefusalReason::KeyChoice { provider, usable } = run.refused().reason else {
        panic!("several keys need a choice");
    };
    assert_eq!(provider, "deepseek");
    assert_eq!(usable.len(), 2, "{usable:?}");
    assert!(usable.contains(&"opencode-go".to_string()));
    assert_eq!(run.count("list"), 0);
}

#[test]
fn a_skipped_computer_is_named_with_its_reason_before_a_new_one_is_offered() {
    let mut run = Run::new(fresh(), vec![machine("computer-eu", "suspended", "eu")]);
    let skipped = asks_region(&mut run).skipped.unwrap();
    assert_eq!(skipped.name, "Pilot");
    assert_eq!(skipped.reason, CloudSkip::OtherRegion(ComputeRegion::Eu));

    let mut hosted = machine("computer-1", "suspended", "us");
    hosted["actions"]["start"] = json!({ "allowed": false, "reason": "computer_host_unavailable" });
    let mut run = Run::new(fresh(), vec![hosted]);
    let asked = asks_region(&mut run);
    assert_eq!(asked.needed, CloudComputerUse::Create);
    assert_eq!(asked.skipped.unwrap().reason, CloudSkip::Unavailable);
}

#[test]
fn editing_after_an_unconfirmed_create_reuses_only_the_computer_operation() {
    let mut run = Run::new(fresh(), vec![]);
    run.world().lost.extend(["create", "create"]);
    let refusal = run.refused();
    assert!(refusal.pending_create.is_some());
    let edited = "Run the linter";
    run.flow = Flow::new(
        run.flow.config.clone(),
        run.flow.secrets.clone(),
        CloudStartRequest {
            pending_create: refusal.pending_create,
            task: edited.into(),
            conversation: fresh(),
            agreed_region: None,
            agreed_key: None,
        },
    );
    for _ in 0..2 {
        run.reply(
            "list",
            200,
            json!({ "computers": [], "computeOffer": offered("us") }),
        );
    }
    run.sent();
    let creates = run.bodies("create");
    assert_eq!(creates.len(), 3);
    assert_eq!(creates[0]["operationKey"], creates[2]["operationKey"]);
    assert_eq!(run.world().created.len(), 1);
    assert_eq!(
        run.bodies("turn")[0]["operation"]["request"]["prompt"],
        edited
    );
}

fn running() -> Vec<Value> {
    vec![machine("computer-1", "running", "us")]
}

#[test]
fn an_earlier_yes_never_resends_a_key_the_computer_no_longer_has() {
    for conversation in [fresh(), existing()] {
        let sent = Run::new(conversation.clone(), running()).sent();

        let mut later = Run::new(conversation.clone(), running());
        later.flow.region_consent = sent.region_consent.clone();
        later.flow.key_consent = sent.key_consent.clone();
        assert!(matches!(later.until_question(), CloudStartStep::AskKey(_)));
        assert_eq!(later.count("key"), 0);
        later.sent();
        assert_eq!(later.count("key"), 1);

        let mut kept = Run::new(conversation, running());
        kept.world().credential = true;
        kept.flow.region_consent = sent.region_consent;
        kept.flow.key_consent = sent.key_consent;
        kept.sent();
        assert!(kept.questions().is_empty());
        assert_eq!(kept.count("key"), 0);
    }
}

#[test]
fn a_connected_key_that_goes_missing_is_asked_about_before_it_is_sent_again() {
    for conversation in [fresh(), existing()] {
        let mut run = Run::new(conversation, running());
        while run.count("key") == 0 {
            let client = CloudClient::new(&run.cloud, &run.secrets, "default", DEFAULT_API_BASE);
            match run.flow.advance(&client) {
                CloudStartStep::AskRegion(asked) => run
                    .flow
                    .answer(CloudAnswer::AgreeRegion(asked.region))
                    .unwrap(),
                CloudStartStep::AskKey(_) => run.flow.answer(CloudAnswer::UseKey).unwrap(),
                _ => {}
            }
        }
        run.world().credential = false;
        run.reply(
            "turn",
            409,
            json!({ "code": "session_computer_unavailable" }),
        );
        assert!(matches!(run.until_question(), CloudStartStep::AskKey(_)));
        assert_eq!(run.count("key"), 1);
        run.sent();
        assert_eq!(run.count("key"), 2);
    }
}

#[test]
fn a_yes_does_not_outlive_a_refused_key_request() {
    for conversation in [fresh(), existing()] {
        let mut run = Run::new(conversation, running());
        run.reply("key", 422, json!({ "code": "invalid_request" }));
        assert!(matches!(run.agree(), CloudStartStep::Refused(_)));
        assert_eq!(run.count("key"), 1);
        let mut step = run.until_question();
        while let CloudStartStep::AskRegion(asked) = &step {
            run.flow
                .answer(CloudAnswer::AgreeRegion(asked.region))
                .unwrap();
            step = run.until_question();
        }
        assert!(matches!(step, CloudStartStep::AskKey(_)), "{step:?}");
        assert_eq!(run.count("key"), 1);
        run.sent();
        assert_eq!(run.count("key"), 2);
    }
}

#[test]
fn a_saved_key_the_computer_cannot_use_is_not_called_a_missing_key() {
    for conversation in [fresh(), existing()] {
        let mut run = Run::with_key(conversation, running(), None);
        run.world().saved = Some(vec!["deepseek"]);
        run.world().saved_unusable = true;
        assert_eq!(
            run.refused().reason,
            CloudRefusalReason::KeyNotConnected {
                provider: "deepseek".into()
            }
        );
    }

    let mut run = Run::with_key(existing(), running(), None);
    run.reply("saved", 503, json!({ "code": "unavailable" }));
    assert_eq!(run.refused().reason, CloudRefusalReason::KeysUnchecked);

    let mut run = Run::with_key(existing(), running(), None);
    assert!(matches!(
        run.refused().reason,
        CloudRefusalReason::KeyMissing { .. }
    ));
}

#[test]
fn an_outdated_computer_is_not_called_an_unavailable_conversation() {
    let mut run = Run::new(fresh(), running());
    run.reply(
        "bind",
        409,
        json!({ "code": "session_computer_update_required" }),
    );
    assert_eq!(run.refused().reason, CloudRefusalReason::ComputerOutdated);
    assert_eq!(run.count("turn"), 0);
}
