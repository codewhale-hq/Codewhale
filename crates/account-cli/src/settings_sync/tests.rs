use std::sync::{Arc, Mutex};

use clap::Parser as _;
use codewhale_secrets::account::{
    AccountAuthBundle, AccountSession, AccountUser, account_auth_slot,
};
use codewhale_secrets::{InMemoryKeyringStore, Secrets};
use serde_json::json;

use super::*;
use crate::tests::{Cli, Commands};

mod choices;

const CANARY: &str = "sk-canary-0123456789";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Refuse {
    Nothing,
    Status(u16),
}

struct Seen {
    method: HttpMethod,
    path: String,
    bearer: Option<String>,
    body: Option<Value>,
    precondition: Option<Precondition>,
}

type Meanwhile = (HttpMethod, Box<dyn FnOnce()>);

struct Server {
    record: Mutex<Option<(Value, u64)>>,
    refuse: Mutex<Refuse>,
    raw: Mutex<Option<Vec<u8>>>,
    seen: Mutex<Vec<Seen>>,
    save_answer: Mutex<Option<(u16, Value)>>,
    meanwhile: Mutex<Option<Meanwhile>>,
}

impl Server {
    fn empty() -> Self {
        Self {
            record: Mutex::new(None),
            refuse: Mutex::new(Refuse::Nothing),
            raw: Mutex::new(None),
            seen: Mutex::new(Vec::new()),
            save_answer: Mutex::new(None),
            meanwhile: Mutex::new(None),
        }
    }

    fn during(&self, method: HttpMethod, work: impl FnOnce() + 'static) {
        *self.meanwhile.lock().unwrap() = Some((method, Box::new(work)));
    }

    fn saves(&self) -> usize {
        self.methods()
            .iter()
            .filter(|method| **method == HttpMethod::Put)
            .count()
    }

    fn holding(settings: Value) -> Self {
        let server = Self::empty();
        server.store(settings, 7);
        server
    }

    fn store(&self, mut settings: Value, revision: u64) {
        settings["schemaVersion"] = 1.into();
        *self.record.lock().unwrap() = Some((settings, revision));
    }

    fn refusing(status: u16) -> Self {
        let server = Self::empty();
        *server.refuse.lock().unwrap() = Refuse::Status(status);
        server
    }

    fn answering(body: Value) -> Self {
        let server = Self::empty();
        *server.raw.lock().unwrap() = Some(body.to_string().into_bytes());
        server
    }

    fn stored(&self) -> Value {
        self.record
            .lock()
            .unwrap()
            .as_ref()
            .map_or(Value::Null, |(settings, _)| settings.clone())
    }

    fn methods(&self) -> Vec<HttpMethod> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .map(|request| request.method)
            .collect()
    }

    fn answer(&self) -> CloudResponse {
        let body = if let Some(raw) = self.raw.lock().unwrap().clone() {
            raw
        } else {
            match self.record.lock().unwrap().as_ref() {
                Some((settings, revision)) => {
                    json!({ "settings": settings, "revision": revision }).to_string()
                }
                None => json!({ "settings": null, "revision": null }).to_string(),
            }
            .into_bytes()
        };
        CloudResponse {
            status: 200,
            body,
            retry_after: None,
        }
    }

    fn handle(
        &self,
        request: CloudRequest,
        precondition: Option<Precondition>,
    ) -> Result<CloudResponse> {
        let status = |status| CloudResponse {
            status,
            body: b"{}".to_vec(),
            retry_after: None,
        };
        let body: Option<Value> = request
            .body
            .as_deref()
            .map(|body| serde_json::from_slice(body).unwrap());
        let put = request.method == HttpMethod::Put;
        let meanwhile = self
            .meanwhile
            .lock()
            .unwrap()
            .take_if(|(method, _)| *method == request.method);
        if let Some((_, work)) = meanwhile {
            work();
        }
        self.seen.lock().unwrap().push(Seen {
            method: request.method,
            path: request.path,
            bearer: request.bearer,
            body: body.clone(),
            precondition,
        });
        if let Refuse::Status(refused) = *self.refuse.lock().unwrap() {
            return Ok(status(refused));
        }
        if put {
            let mut record = self.record.lock().unwrap();
            let next = match (record.as_ref(), precondition) {
                (_, None) => return Ok(status(428)),
                (None, Some(Precondition::NothingSaved)) => 1,
                (Some((_, held)), Some(Precondition::Revision(sent))) if *held == sent => held + 1,
                _ => return Ok(status(412)),
            };
            *record = Some((body.unwrap()["settings"].clone(), next));
            if let Some((status, answer)) = self.save_answer.lock().unwrap().take() {
                return Ok(CloudResponse {
                    status,
                    body: answer.to_string().into_bytes(),
                    retry_after: None,
                });
            }
        }
        Ok(self.answer())
    }
}

impl CloudTransport for Server {
    fn execute(&self, request: CloudRequest) -> Result<CloudResponse> {
        self.handle(request, None)
    }

    fn execute_if(
        &self,
        request: CloudRequest,
        precondition: Precondition,
    ) -> Result<CloudResponse> {
        self.handle(request, Some(precondition))
    }
}

struct Computer {
    dir: tempfile::TempDir,
    view: Mutex<ComputerView>,
    background: bool,
    unusable_providers: Vec<&'static str>,
    broken: bool,
    applied: Mutex<Vec<SyncedSettings>>,
}

fn model(provider: &str, model: &str) -> SyncedModel {
    SyncedModel {
        provider: provider.into(),
        model: model.into(),
    }
}

impl Computer {
    fn fresh() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
            view: Mutex::new(ComputerView {
                settings: SyncedSettings {
                    theme: Some("underwater".into()),
                    model_preferences: None,
                    language: None,
                    default_model: Some(model("deepseek", "deepseek-v4-pro")),
                    pinned_models: Some(Vec::new()),
                },
                unchosen: vec![
                    SyncedField::Theme,
                    SyncedField::DefaultModel,
                    SyncedField::PinnedModels,
                ],
                unproven: Vec::new(),
                held_back: Vec::new(),
                provider: Some("deepseek".into()),
            }),
            background: false,
            unusable_providers: Vec::new(),
            broken: false,
            applied: Mutex::new(Vec::new()),
        }
    }

    fn choose(&self, field: SyncedField, settings: SyncedSettings) {
        let mut view = self.view.lock().unwrap();
        view.settings.copy(field, &settings);
        view.unchosen.retain(|unchosen| *unchosen != field);
        view.unproven.retain(|unproven| *unproven != field);
    }

    fn choose_theme(&self, theme: &str) {
        self.choose(
            SyncedField::Theme,
            SyncedSettings {
                theme: Some(theme.into()),
                ..Default::default()
            },
        );
    }

    fn choose_model(&self, provider: &str, name: &str) {
        self.choose(
            SyncedField::DefaultModel,
            SyncedSettings {
                default_model: Some(model(provider, name)),
                ..Default::default()
            },
        );
        self.view.lock().unwrap().provider = Some(provider.into());
    }

    fn state(&self) -> SyncState {
        SyncState::load(&self.state_path().unwrap()).unwrap()
    }

    fn turned_on(self, account: &str) -> Self {
        SyncState {
            consent: Consent::On,
            account: Some(account_hash(account)),
            ..SyncState::default()
        }
        .save(&self.state_path().unwrap())
        .unwrap();
        self
    }

    fn untouched(&self) -> bool {
        self.applied.lock().unwrap().is_empty()
    }
}

impl ComputerSettings for Computer {
    fn state_path(&self) -> Result<PathBuf> {
        Ok(self.dir.path().join("settings.sync.json"))
    }

    fn read(&self) -> Result<ComputerView> {
        if self.broken {
            bail!("The settings file on this computer cannot be read");
        }
        Ok(self.view.lock().unwrap().clone())
    }

    fn usable(&self, account: &SyncedSettings) -> Result<UsableHere> {
        let mut usable = UsableHere {
            settings: account.clone(),
            held_back: Vec::new(),
        };
        if self.background && usable.settings.theme.take().is_some() {
            usable
                .held_back
                .push((SyncedField::Theme, HeldBack::BackgroundColor));
        }
        let blocked =
            |entry: &SyncedModel| self.unusable_providers.contains(&entry.provider.as_str());
        if usable
            .settings
            .default_model
            .take_if(|entry| blocked(entry))
            .is_some()
        {
            usable
                .held_back
                .push((SyncedField::DefaultModel, HeldBack::CustomProvider));
        }
        if let Some(pins) = usable.settings.pinned_models.as_mut() {
            let before = pins.len();
            pins.retain(|entry| !blocked(entry));
            if pins.len() != before {
                usable
                    .held_back
                    .push((SyncedField::PinnedModels, HeldBack::CustomProvider));
            }
        }
        Ok(usable)
    }

    fn apply(&self, changes: &SyncedSettings) -> Result<()> {
        let mut view = self.view.lock().unwrap();
        for field in SyncedField::ALL {
            if changes.has(field) {
                view.settings.copy(field, changes);
                view.unchosen.retain(|unchosen| *unchosen != field);
            }
        }
        if let Some(entry) = changes.default_model.as_ref() {
            view.provider = Some(entry.provider.clone());
        }
        self.applied.lock().unwrap().push(changes.clone());
        Ok(())
    }
}

struct SignIn {
    secrets: Secrets,
    store: AccountSessionStore,
}

impl SignIn {
    fn out() -> Self {
        let secrets = Secrets::new(Arc::new(InMemoryKeyringStore::new()));
        let store = AccountSessionStore::new(secrets.clone(), Some("default"), DEFAULT_API_BASE);
        Self { secrets, store }
    }

    fn as_account(id: &str) -> Self {
        let sign_in = Self::out();
        sign_in.save(id, "2099-01-01T00:00:00Z");
        sign_in
    }

    fn save(&self, id: &str, expires_at: &str) {
        self.store
            .save(AccountAuthBundle {
                token_type: "Bearer".into(),
                access_token: format!("access-{id}"),
                refresh_token: format!("refresh-{id}"),
                session: Some(AccountSession {
                    id: format!("session-{id}"),
                    provider: "github".into(),
                    expires_at: expires_at.into(),
                    ..AccountSession::default()
                }),
                user: Some(AccountUser {
                    id: id.into(),
                    ..AccountUser::default()
                }),
            })
            .unwrap();
    }

    fn enroll_device(&self) {
        let slot = account_auth_slot("default", DEFAULT_API_BASE);
        let mut record: Value =
            serde_json::from_str(&self.secrets.get(&slot).unwrap().unwrap()).unwrap();
        record["deviceEnrollment"] = true.into();
        self.secrets.set(&slot, &record.to_string()).unwrap();
    }

    fn fingerprint(&self) -> String {
        self.store.snapshot().unwrap().fingerprint()
    }

    fn check(&self, server: &Server, computer: &Computer) -> Option<BackgroundSync> {
        background_with(server, &self.store, computer, Utc::now()).unwrap()
    }

    fn run(
        &self,
        server: &Server,
        computer: &Computer,
        words: &[&str],
        answers: Option<&str>,
    ) -> (Result<()>, String) {
        self.run_at(server, computer, words, answers, DEFAULT_API_BASE, false)
    }

    fn run_at(
        &self,
        server: &Server,
        computer: &Computer,
        words: &[&str],
        answers: Option<&str>,
        api_base: &str,
        machine_key: bool,
    ) -> (Result<()>, String) {
        let argv = ["codewhale", "account"].iter().chain(words).copied();
        let Some(Commands::Account(args)) = Cli::try_parse_from(argv).unwrap().command else {
            panic!("expected an account command");
        };
        let client = CloudClient::new(server, &self.secrets, "default", api_base);
        let mut input = answers.map(|text| std::io::Cursor::new(text.to_string()));
        let mut out = Vec::new();
        let result = run_command(
            args.command,
            input.as_mut().map(|input| input as &mut dyn BufRead),
            &client,
            api_base,
            machine_key,
            computer,
            &mut out,
        );
        (result, String::from_utf8(out).unwrap())
    }
}

#[test]
fn a_first_push_creates_the_record_and_a_later_one_names_its_revision() {
    let me = SignIn::as_account("a");
    let server = Server::empty();
    let computer = Computer::fresh();
    computer.choose_theme("claude");

    let (result, output) = me.run(&server, &computer, &["push", "--yes"], None);
    result.unwrap();
    assert!(output.contains("theme: not set -> claude"));
    assert_eq!(
        server.stored(),
        json!({ "schemaVersion": 1, "theme": "claude" })
    );

    computer.choose_theme("dark");
    me.run(&server, &computer, &["push", "--yes"], None)
        .0
        .unwrap();
    let seen = server.seen.lock().unwrap();
    let conditions: Vec<_> = seen
        .iter()
        .filter(|request| request.method == HttpMethod::Put)
        .map(|request| request.precondition)
        .collect();
    assert_eq!(
        conditions,
        [
            Some(Precondition::NothingSaved),
            Some(Precondition::Revision(1))
        ]
    );
    assert!(seen.iter().all(|request| {
        request.path == ENGINE_SETTINGS_PATH && request.bearer.as_deref() == Some("access-a")
    }));
}

#[test]
fn dry_runs_show_every_change_and_write_nothing() {
    let me = SignIn::as_account("a");
    let server = Server::holding(json!({
        "theme": "claude",
        "language": "fr",
        "pinnedModels": [{ "provider": "zai", "model": "GLM-5.2" }]
    }));
    let computer = Computer::fresh();
    let before = server.stored();

    let (result, output) = me.run(&server, &computer, &["pull", "--dry-run"], None);
    result.unwrap();
    for line in [
        "theme: underwater -> claude",
        "language: not set -> fr",
        "pinned models: not set -> GLM-5.2 from zai",
        "Nothing was changed.",
    ] {
        assert!(output.contains(line), "{line} missing in {output}");
    }
    computer.choose_theme("dark");
    let (result, output) = me.run(&server, &computer, &["push", "--dry-run"], None);
    result.unwrap();
    assert!(output.contains("theme: claude -> dark"));
    assert!(!output.contains("language:"));

    assert!(computer.untouched());
    assert!(!computer.state_path().unwrap().exists());
    assert_eq!(server.stored(), before);
    assert!(
        server
            .methods()
            .iter()
            .all(|method| *method == HttpMethod::Get)
    );
}

#[test]
fn a_transfer_needs_a_yes_and_cannot_guess_one() {
    let me = SignIn::as_account("a");
    let server = Server::holding(json!({ "theme": "claude" }));
    let computer = Computer::fresh();

    assert!(me.run(&server, &computer, &["pull"], None).0.is_err());
    let (result, output) = me.run(&server, &computer, &["pull"], Some("\n"));
    result.unwrap();
    assert!(output.contains("Nothing was changed."));
    assert!(computer.untouched());

    me.run(&server, &computer, &["pull"], Some("y\n"))
        .0
        .unwrap();
    assert_eq!(
        computer.read().unwrap().settings.theme.as_deref(),
        Some("claude")
    );
    assert_eq!(computer.state().consent, Consent::NotAsked);
}

#[test]
fn a_new_provider_is_asked_about_even_with_yes() {
    let me = SignIn::as_account("a");
    let server =
        Server::holding(json!({ "defaultModel": { "provider": "zai", "model": "GLM-5.2" } }));
    let computer = Computer::fresh();

    let (result, output) = me.run(&server, &computer, &["pull", "--yes"], None);
    result.unwrap();
    assert!(output.contains("GLM-5.2 from zai"));
    assert!(computer.untouched());

    me.run(&server, &computer, &["pull"], Some("n\n"))
        .0
        .unwrap();
    assert!(computer.untouched());
    me.run(&server, &computer, &["pull"], Some("y\n"))
        .0
        .unwrap();
    assert_eq!(
        computer.read().unwrap().settings.default_model,
        Some(model("zai", "GLM-5.2"))
    );
}

#[test]
fn answers_that_cannot_be_trusted_change_nothing() {
    let good = json!({ "schemaVersion": 1, "theme": "claude" });
    let answers = [
        json!({ "settings": good }),
        json!({ "settings": good, "revision": null }),
        json!({ "settings": good, "revision": "seven" }),
        json!({ "revision": 3 }),
        json!({}),
        json!({ "settings": { "theme": "claude" }, "revision": 3 }),
        json!({ "settings": { "schemaVersion": 2, "theme": "claude" }, "revision": 3 }),
        json!({ "settings": { "schemaVersion": 1, "apiKey": CANARY }, "revision": 3 }),
        json!({ "settings": { "schemaVersion": 1, "theme": "../../etc" }, "revision": 3 }),
        json!({ "settings": good, "revision": 3, "padding": "x".repeat(MAX_ANSWER_BYTES) }),
    ];
    for answer in answers {
        let me = SignIn::as_account("a");
        let server = Server::answering(answer.clone());
        let computer = Computer::fresh();
        computer.choose_theme("dark");
        for words in [["pull", "--yes"], ["push", "--yes"]] {
            assert!(
                me.run(&server, &computer, &words, None).0.is_err(),
                "{answer}"
            );
        }
        assert_eq!(me.check(&server, &computer), None, "{answer}");
        let computer = computer.turned_on("a");
        assert_eq!(me.check(&server, &computer), None, "{answer}");
        assert!(computer.untouched());
        assert!(!server.methods().contains(&HttpMethod::Put), "{answer}");
    }
}

#[test]
fn an_unavailable_service_is_said_only_when_asked() {
    for status in [404, 503] {
        let me = SignIn::as_account("a");
        let server = Server::refusing(status);
        let computer = Computer::fresh();
        computer.choose_theme("dark");
        let error = me
            .run(&server, &computer, &["pull", "--yes"], None)
            .0
            .unwrap_err();
        assert_eq!(
            error.downcast_ref::<SyncRefusal>(),
            Some(&SyncRefusal::Unavailable)
        );
        assert_eq!(me.check(&server, &computer), None);
        assert!(!computer.state_path().unwrap().exists());
    }
}

#[test]
fn the_question_needs_a_real_answer_and_something_to_sync() {
    let me = SignIn::as_account("a");
    let account = account_hash("a");
    let computer = Computer::fresh();
    assert_eq!(me.check(&Server::empty(), &computer), None);
    assert_eq!(
        me.check(&Server::holding(json!({ "theme": "claude" })), &computer),
        Some(BackgroundSync::Ask {
            account: account.clone()
        })
    );
    computer.choose_theme("dark");
    let server = Server::empty();
    assert_eq!(
        me.check(&server, &computer),
        Some(BackgroundSync::Ask {
            account: account.clone()
        })
    );
    assert_eq!(server.methods(), [HttpMethod::Get]);
    assert!(!computer.state_path().unwrap().exists());

    answer_question(&computer, &account, false).unwrap();
    assert_eq!(me.check(&server, &computer), None);
    assert_eq!(
        server.methods().len(),
        1,
        "a remembered no asks for nothing"
    );
}

#[test]
fn a_yes_saves_choices_from_here_and_stages_the_rest_for_the_next_launch() {
    let me = SignIn::as_account("a");
    let server = Server::holding(json!({
        "theme": "claude",
        "defaultModel": { "provider": "deepseek", "model": "deepseek-flash" }
    }));
    let computer = Computer::fresh();
    computer.choose(
        SyncedField::Language,
        SyncedSettings {
            language: Some("ja".into()),
            ..Default::default()
        },
    );
    answer_question(&computer, &account_hash("a"), true).unwrap();

    assert_eq!(
        me.check(&server, &computer),
        Some(BackgroundSync::Done(SyncNews {
            waiting: true,
            offered: None,
            disagree: false,
        }))
    );
    assert!(computer.untouched(), "a running session keeps its settings");
    assert_eq!(server.stored()["language"], "ja");
    assert_eq!(server.stored()["theme"], "claude");

    let requests = server.methods().len();
    assert!(apply_waiting_with(&me.store, &computer).unwrap());
    assert_eq!(server.methods().len(), requests, "launch makes no request");
    let settings = computer.read().unwrap().settings;
    assert_eq!(settings.theme.as_deref(), Some("claude"));
    assert_eq!(
        settings.default_model,
        Some(model("deepseek", "deepseek-flash"))
    );
    assert!(!apply_waiting_with(&me.store, &computer).unwrap());
    assert_eq!(
        me.check(&server, &computer),
        Some(BackgroundSync::Done(SyncNews::default()))
    );
}

#[test]
fn staged_values_never_replace_a_newer_choice_or_reach_another_account() {
    let server = Server::holding(json!({ "theme": "claude" }));
    let me = SignIn::as_account("a");
    let computer = Computer::fresh().turned_on("a");
    me.check(&server, &computer);
    computer.choose_theme("dark");
    assert!(!apply_waiting_with(&me.store, &computer).unwrap());
    assert!(computer.untouched());

    let computer = Computer::fresh().turned_on("a");
    me.check(&server, &computer);
    for other in [SignIn::as_account("b"), SignIn::out()] {
        assert!(!apply_waiting_with(&other.store, &computer).unwrap());
    }
    assert!(computer.untouched());

    me.run(&server, &computer, &["sync", "off"], None)
        .0
        .unwrap();
    assert!(!apply_waiting_with(&me.store, &computer).unwrap());
    assert!(computer.untouched());
}

#[test]
fn going_back_to_the_shipped_default_leaves_the_account_alone() {
    let me = SignIn::as_account("a");
    let server = Server::holding(json!({ "theme": "claude" }));
    let computer = Computer::fresh().turned_on("a");
    me.check(&server, &computer);
    apply_waiting_with(&me.store, &computer).unwrap();
    assert_eq!(server.stored()["theme"], "claude");

    computer.choose_theme("underwater");
    computer
        .view
        .lock()
        .unwrap()
        .unchosen
        .push(SyncedField::Theme);
    assert_eq!(
        me.check(&server, &computer),
        Some(BackgroundSync::Done(SyncNews::default()))
    );
    assert_eq!(server.stored()["theme"], "claude");
    assert_eq!(server.saves(), 0);
}

#[test]
fn a_provider_change_is_offered_once_and_never_staged() {
    let me = SignIn::as_account("a");
    let server =
        Server::holding(json!({ "defaultModel": { "provider": "zai", "model": "GLM-5.2" } }));
    let computer = Computer::fresh().turned_on("a");
    assert_eq!(
        me.check(&server, &computer),
        Some(BackgroundSync::Done(SyncNews {
            waiting: false,
            offered: Some(model("zai", "GLM-5.2")),
            disagree: false,
        }))
    );
    assert_eq!(computer.state().waiting, None);
    assert_eq!(
        me.check(&server, &computer),
        Some(BackgroundSync::Done(SyncNews::default()))
    );
    assert!(computer.untouched());
    assert_eq!(server.stored()["defaultModel"]["provider"], "zai");
}

#[test]
fn two_different_choices_are_left_alone_and_mentioned_once() {
    let me = SignIn::as_account("a");
    let server = Server::holding(json!({ "theme": "claude" }));
    let computer = Computer::fresh().turned_on("a");
    computer.choose_theme("dark");
    assert_eq!(
        me.check(&server, &computer),
        Some(BackgroundSync::Done(SyncNews {
            waiting: false,
            offered: None,
            disagree: true,
        }))
    );
    assert_eq!(
        me.check(&server, &computer),
        Some(BackgroundSync::Done(SyncNews::default()))
    );
    assert_eq!(server.stored()["theme"], "claude");
    assert!(computer.untouched());
}

#[test]
fn a_background_color_keeps_the_account_theme_away() {
    let me = SignIn::as_account("a");
    let server = Server::holding(json!({ "theme": "claude" }));
    let mut computer = Computer::fresh();
    computer.background = true;
    let (result, output) = me.run(&server, &computer, &["pull", "--yes"], None);
    result.unwrap();
    assert!(output.contains("background color"));
    let computer = computer.turned_on("a");
    me.check(&server, &computer);
    apply_waiting_with(&me.store, &computer).unwrap();
    assert!(computer.untouched());
    assert_eq!(server.stored()["theme"], "claude");
}

#[test]
fn models_on_a_custom_provider_stay_put_in_both_directions() {
    let me = SignIn::as_account("a");
    let server = Server::holding(json!({
        "defaultModel": { "provider": "openai", "model": "gpt-5.6" },
        "pinnedModels": [
            { "provider": "openai", "model": "gpt-5.6" },
            { "provider": "zai", "model": "GLM-5.2" }
        ]
    }));
    let mut computer = Computer::fresh();
    computer.unusable_providers = vec!["openai"];
    {
        let mut view = computer.view.lock().unwrap();
        view.settings.default_model = None;
        view.unchosen
            .retain(|field| *field != SyncedField::DefaultModel);
        view.held_back
            .push((SyncedField::DefaultModel, HeldBack::CustomProvider));
        view.provider = Some("openai".into());
    }
    let computer = computer.turned_on("a");
    me.check(&server, &computer);
    apply_waiting_with(&me.store, &computer).unwrap();
    let settings = computer.read().unwrap().settings;
    assert_eq!(settings.default_model, None);
    assert_eq!(settings.pinned_models, Some(vec![model("zai", "GLM-5.2")]));

    computer.choose(
        SyncedField::PinnedModels,
        SyncedSettings {
            pinned_models: Some(vec![model("deepseek", "deepseek-flash")]),
            ..Default::default()
        },
    );
    me.check(&server, &computer);
    assert_eq!(
        server.stored()["pinnedModels"],
        json!([
            { "provider": "deepseek", "model": "deepseek-flash" },
            { "provider": "openai", "model": "gpt-5.6" }
        ]),
        "a pin this computer cannot use is not dropped from the account"
    );
    assert_eq!(server.stored()["defaultModel"]["provider"], "openai");
}

#[test]
fn a_different_account_waits_for_a_preview_and_a_yes() {
    let server = Server::holding(json!({ "theme": "claude" }));
    let computer = Computer::fresh().turned_on("a");
    let other = SignIn::as_account("b");
    assert_eq!(other.check(&server, &computer), None);
    assert!(server.methods().is_empty());

    assert!(
        other
            .run(&server, &computer, &["pull", "--yes"], None)
            .0
            .is_err()
    );
    let (result, output) = other.run(&server, &computer, &["pull"], Some("n\n"));
    result.unwrap();
    assert!(output.contains("underwater -> claude"));
    assert!(output.contains("different Codewhale account"));
    assert!(computer.untouched());
    assert_eq!(computer.state().account, Some(account_hash("a")));

    other
        .run(&server, &computer, &["pull"], Some("y\ny\n"))
        .0
        .unwrap();
    assert!(!computer.untouched());
    assert_eq!(computer.state().account, Some(account_hash("b")));
    assert_eq!(computer.state().consent, Consent::NotAsked);
}

#[test]
fn the_background_check_is_one_plain_request_that_gives_up_on_401() {
    let me = SignIn::as_account("a");
    let server = Server::refusing(401);
    let computer = Computer::fresh().turned_on("a");
    computer.choose_theme("dark");
    let before = (me.fingerprint(), computer.state());
    assert_eq!(me.check(&server, &computer), None);
    assert_eq!(server.methods(), [HttpMethod::Get]);
    assert_eq!((me.fingerprint(), computer.state()), before);

    let server = Server::holding(json!({ "theme": "claude" }));
    me.check(&server, &computer);
    assert_eq!(me.fingerprint(), before.0, "the sign-in is never rewritten");
}

#[test]
fn a_lost_race_keeps_the_newer_account_settings() {
    let me = SignIn::as_account("a");
    let computer = Computer::fresh();
    computer.choose_theme("dark");
    let server = Server::holding(json!({ "language": "fr" }));
    *server.raw.lock().unwrap() = Some(
        json!({ "settings": { "schemaVersion": 1, "language": "fr" }, "revision": 6 })
            .to_string()
            .into_bytes(),
    );
    let error = me
        .run(&server, &computer, &["push", "--yes"], None)
        .0
        .unwrap_err();
    assert_eq!(
        error.downcast_ref::<SyncRefusal>(),
        Some(&SyncRefusal::ChangedElsewhere)
    );
    assert_eq!(
        server.stored(),
        json!({ "schemaVersion": 1, "language": "fr" })
    );
    assert!(!computer.state_path().unwrap().exists());
}

#[test]
fn no_request_leaves_without_a_plain_sign_in() {
    let server = Server::holding(json!({ "theme": "claude" }));
    let expired = SignIn::out();
    expired.save("a", "2020-01-01T00:00:00Z");
    let device = SignIn::as_account("a");
    device.enroll_device();
    let computer = Computer::fresh().turned_on("a");
    for sign_in in [&SignIn::out(), &expired, &device] {
        assert_eq!(sign_in.check(&server, &computer), None);
    }
    assert!(
        SignIn::out()
            .run(&server, &computer, &["pull", "--yes"], None)
            .0
            .is_err()
    );
    let error = device
        .run(&server, &computer, &["push", "--yes"], None)
        .0
        .unwrap_err();
    assert_eq!(
        error.downcast_ref::<SyncRefusal>(),
        Some(&SyncRefusal::DeviceSession)
    );

    let me = SignIn::as_account("a");
    let (keyed, _) = me.run_at(
        &server,
        &computer,
        &["pull", "--yes"],
        None,
        DEFAULT_API_BASE,
        true,
    );
    assert!(keyed.unwrap_err().to_string().contains("CODEWHALE_API_KEY"));
    let elsewhere = "https://elsewhere.example";
    assert!(
        me.run_at(
            &server,
            &computer,
            &["pull", "--yes"],
            None,
            elsewhere,
            false
        )
        .0
        .is_err()
    );
    assert!(server.methods().is_empty());
}

#[test]
fn a_broken_settings_file_stops_before_any_request() {
    let me = SignIn::as_account("a");
    let server = Server::holding(json!({ "theme": "claude" }));
    let mut computer = Computer::fresh().turned_on("a");
    computer.broken = true;
    assert!(background_with(&server, &me.store, &computer, Utc::now()).is_err());
    assert!(
        me.run(&server, &computer, &["push", "--yes"], None)
            .0
            .is_err()
    );
    assert!(server.methods().is_empty());
}

#[test]
fn one_command_turns_sync_off_even_signed_out_or_damaged() {
    let me = SignIn::as_account("a");
    let server = Server::empty();
    let computer = Computer::fresh();
    computer.choose_theme("dark");
    let (result, output) = me.run(&server, &computer, &["sync", "on"], Some("y\n"));
    result.unwrap();
    assert!(output.contains("codewhale account sync off"));
    assert_eq!(computer.state().consent, Consent::On);
    let requests = server.methods().len();

    std::fs::write(computer.state_path().unwrap(), b"not json").unwrap();
    SignIn::out()
        .run(&server, &computer, &["sync", "off"], None)
        .0
        .unwrap();
    assert_eq!(computer.state().consent, Consent::Off);
    assert_eq!(me.check(&server, &computer), None);
    assert_eq!(server.methods().len(), requests);
}

#[test]
fn only_the_four_settings_ever_leave_and_the_record_names_nobody() {
    let me = SignIn::as_account("person-42");
    let server = Server::empty();
    let computer = Computer::fresh();
    computer.choose_theme("dark");
    computer.choose_model("zai", "GLM-5.2");
    me.run(&server, &computer, &["sync", "on", "--yes"], None)
        .0
        .unwrap();
    let seen = server.seen.lock().unwrap();
    let body = seen
        .iter()
        .find_map(|request| request.body.as_ref())
        .unwrap();
    let mut keys: Vec<_> = body["settings"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    keys.sort();
    assert_eq!(keys, ["defaultModel", "schemaVersion", "theme"]);
    let record = std::fs::read_to_string(computer.state_path().unwrap()).unwrap();
    for private in ["person-42", "access-", "refresh-", "session-"] {
        assert!(!record.contains(private));
    }
}

#[test]
fn names_that_look_like_keys_paths_or_addresses_are_refused() {
    for name in [
        CANARY,
        "cwc_key_abc",
        "/Users/someone/model.gguf",
        "C:/models/model.gguf",
        "../model",
        "https://host.example/v1",
        "arn:aws:bedrock:us-east-1:123456789012:inference-profile/x",
        "name with spaces",
        "",
    ] {
        assert!(!is_plain_model(&model("openai", name)), "{name}");
        assert!(
            wire::document_body(&SyncedSettings {
                pinned_models: Some(vec![model("openai", name)]),
                ..Default::default()
            })
            .is_err()
        );
    }
    for name in ["GLM-5.2", "anthropic/claude-opus-5.6", "llama3:70b", "auto"] {
        assert!(is_plain_model(&model("openai", name)), "{name}");
    }
}

#[test]
fn oversized_settings_are_refused_before_sending() {
    let pins = (0..2_000)
        .map(|index| model("openai", &format!("model-with-a-long-name-{index}")))
        .collect();
    assert_eq!(
        wire::document_body(&SyncedSettings {
            pinned_models: Some(pins),
            ..Default::default()
        })
        .unwrap_err()
        .downcast_ref::<SyncRefusal>(),
        Some(&SyncRefusal::TooLarge)
    );
}

#[test]
fn the_real_transport_sends_the_two_conditions() {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}", server.server_addr());
    let transport = ReqwestTransport::new(validate_api_base(&base).unwrap().url).unwrap();
    let worker = std::thread::spawn(move || {
        let mut seen = Vec::new();
        for _ in 0..2 {
            let request = server.recv().unwrap();
            seen.push(
                request
                    .headers()
                    .iter()
                    .filter(|header| {
                        header.field.equiv("If-Match") || header.field.equiv("If-None-Match")
                    })
                    .map(|header| format!("{}: {}", header.field, header.value))
                    .collect::<Vec<_>>()
                    .join("\n")
                    .to_ascii_lowercase(),
            );
            request
                .respond(tiny_http::Response::from_string("{}"))
                .unwrap();
        }
        seen
    });
    for precondition in [Precondition::Revision(7), Precondition::NothingSaved] {
        transport
            .execute_if(
                CloudRequest {
                    method: HttpMethod::Put,
                    path: ENGINE_SETTINGS_PATH.into(),
                    bearer: None,
                    body: Some(b"{}".to_vec()),
                },
                precondition,
            )
            .unwrap();
    }
    assert_eq!(
        worker.join().unwrap(),
        ["if-match: \"7\"", "if-none-match: *"]
    );
}

#[test]
fn portable_choices_never_require_a_resolved_model() {
    let settings = SyncedSettings {
        model_preferences: Some(
            [
                ("openai-codex".into(), PortablePreference::Recommended {}),
                (
                    "anthropic".into(),
                    PortablePreference::LatestFamily {
                        model_family: "sonnet".into(),
                    },
                ),
                (
                    "deepseek".into(),
                    PortablePreference::Pinned {
                        model: "deepseek-v4-pro".into(),
                    },
                ),
            ]
            .into_iter()
            .collect(),
        ),
        ..Default::default()
    };
    let body: serde_json::Value =
        serde_json::from_slice(&wire::document_body(&settings).unwrap()).unwrap();
    assert_eq!(
        body["settings"]["modelPreferences"],
        json!({
            "openai-codex":{"mode":"recommended"},
            "anthropic":{"mode":"latest_family","model_family":"sonnet"},
            "deepseek":{"mode":"pinned","model":"deepseek-v4-pro"}
        })
    );
    assert!(
        serde_json::from_value::<PortablePreference>(
            json!({"mode":"recommended","model":"gpt-stale"})
        )
        .is_err()
    );
}

#[test]
fn disjoint_provider_choices_travel_both_ways_without_a_conflict() {
    let mut local = ComputerView::default();
    local.settings.model_preferences = Some(
        [("deepseek".into(), PortablePreference::Recommended {})]
            .into_iter()
            .collect(),
    );
    let mut remote = UsableHere::default();
    remote.settings.model_preferences = Some(
        [(
            "anthropic".into(),
            PortablePreference::LatestFamily {
                model_family: "sonnet".into(),
            },
        )]
        .into_iter()
        .collect(),
    );
    local
        .held_back
        .push((SyncedField::ModelPreferences, HeldBack::CustomProvider));
    let result = plan::Plan::merge(&local, &remote, &SyncState::default());
    assert!(result.disagree.is_empty());
    assert_eq!(
        result.to_account.model_preferences,
        local.settings.model_preferences
    );
    assert_eq!(
        result.to_computer.model_preferences,
        remote.settings.model_preferences
    );
    let doc = result.document(&remote.settings, &remote);
    assert_eq!(doc.model_preferences.as_ref().unwrap().len(), 2);
    assert_eq!(
        result.remote_view(&remote).model_preferences,
        doc.model_preferences
    );
}

#[test]
fn pending_family_download_does_not_hide_a_settled_provider() {
    let mut local = ComputerView::default();
    let mut remote = UsableHere::default();
    let mut state = SyncState::default();
    let choice = PortablePreference::Recommended {};
    local.settings.model_preferences =
        Some([("deepseek".into(), choice.clone())].into_iter().collect());
    remote.settings.model_preferences = Some(
        [
            ("deepseek".into(), choice.clone()),
            ("anthropic".into(), choice),
        ]
        .into_iter()
        .collect(),
    );
    state.settle_matching(&local.settings, &remote.settings);
    remote.settings.model_preferences.as_mut().unwrap().insert(
        "deepseek".into(),
        PortablePreference::LatestFamily {
            model_family: "pro".into(),
        },
    );
    let result = plan::Plan::merge(&local, &remote, &state);
    assert!(result.disagree.is_empty());
    assert_eq!(
        result.to_computer.model_preferences,
        remote.settings.model_preferences
    );
}
