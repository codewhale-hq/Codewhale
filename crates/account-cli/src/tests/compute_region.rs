use super::*;
use serde_json::Value;

const ID: &str = "123e4567-e89b-42d3-a456-426614174000";
const MODEL_KEY: &str = "fixture-model-key";
const US: (&str, &str) = ("us", "the United States");
const EU: (&str, &str) = ("eu", "the EU or the UK");

pub(super) fn saved(region: &str) -> Value {
    let mut record = computer(ID, "suspended");
    record["computeRegion"] = json!(region);
    record["consentRequired"] = json!(true);
    record
}

pub(super) fn listing(region: &str) -> Value {
    json!({
        "computers": [saved(region)],
        "computeOffer": { "available": true, "lane": "open", "computeRegion": region },
    })
}

fn me() -> Scripted {
    reply(200, account("acct-123"))
}

fn offers(region: &str) -> Scripted {
    reply(200, listing(region))
}

fn created(region: &str) -> Scripted {
    reply(201, json!({ "computer": saved(region) }))
}

fn started(region: &str) -> Scripted {
    let mut machine = saved(region);
    machine["status"] = json!("running");
    reply(200, json!({ "computer": machine }))
}

struct Ran {
    result: Result<()>,
    output: String,
    requests: Vec<CloudRequest>,
}

impl Ran {
    fn refusal(&self) -> String {
        chain(self.result.as_ref().unwrap_err())
    }

    fn sent(&self) -> Vec<(&str, Value)> {
        self.requests
            .iter()
            .filter(|request| request.method != HttpMethod::Get)
            .map(|request| {
                let body = request.body.as_ref().map(|_| body_of(request));
                (request.path.as_str(), body.unwrap_or_default())
            })
            .collect()
    }
}

fn run_with_model(
    (provider, model): (&str, &str),
    argv: &[&str],
    input: Option<&mut dyn io::BufRead>,
    secrets: &Secrets,
    transport: &impl CloudTransport,
) -> (Result<()>, String) {
    let (_temp, mut config) = test_config();
    config.config.provider = ProviderKind::parse(provider).unwrap();
    let settings = config
        .config
        .providers
        .for_provider_mut(config.config.provider);
    settings.api_key = Some(MODEL_KEY.into());
    settings.model = Some(model.into());
    let mut args = vec!["codewhale", "account"];
    args.extend_from_slice(argv);
    let mut output = Vec::new();
    let result = run_with(
        input,
        command(&args),
        "default",
        DEFAULT_API_BASE,
        &mut config,
        secrets,
        secrets,
        &machine::MachineKeyEnv::default(),
        transport,
        &mut output,
        &mut |_| bail!("unexpected key read"),
        &mut |_| true,
        &mut |_| {},
    );
    (result, String::from_utf8(output).unwrap())
}

fn run_from(
    argv: &[&str],
    input: Option<&mut dyn io::BufRead>,
    secrets: &Secrets,
    transport: &impl CloudTransport,
) -> (Result<()>, String) {
    run_with_model(
        ("deepseek", "deepseek-flash"),
        argv,
        input,
        secrets,
        transport,
    )
}

fn run(argv: &[&str], answer: Option<&str>, steps: Vec<Scripted>) -> Ran {
    let transport = ScriptedTransport::new(steps);
    let mut typed = answer.map(str::as_bytes);
    let (result, output) = run_from(
        argv,
        typed.as_mut().map(|typed| typed as &mut dyn io::BufRead),
        &signed_in(),
        &transport,
    );
    let requests = std::mem::take(&mut *transport.requests());
    Ran {
        result,
        output,
        requests,
    }
}

#[test]
fn create_and_start_name_the_place_and_confirm_exactly_that_region() {
    for (region, place) in [US, EU] {
        let create = run(
            &["computers", "create", "Pilot", "--region", region],
            None,
            vec![me(), offers(region), created(region)],
        );
        create.result.as_ref().unwrap();
        assert_eq!(
            create.sent(),
            [(
                "/api/computers",
                json!({ "name": "Pilot", "computeRegionOptIn": region })
            )]
        );
        assert!(create.output.contains("Saved Computer identity"));

        let start = run(
            &["computers", "start", ID, "--region", region],
            None,
            vec![me(), offers(region), started(region)],
        );
        start.result.as_ref().unwrap();
        assert_eq!(
            start.sent(),
            [(
                format!("/api/computers/{ID}/start").as_str(),
                json!({ "computeRegionOptIn": region })
            )]
        );
        assert!(start.output.contains("Status: running"));

        for output in [create.output, start.output] {
            assert!(
                output.starts_with(&format!("This computer will run in {place}.\n")),
                "{output}"
            );
            assert!(output.contains(&format!("Runs in: {place}\n")), "{output}");
            assert!(!output.contains("[y/N]"));
        }
    }
}

#[test]
fn a_script_without_the_flag_is_refused_and_told_which_flag_to_add() {
    for (region, place) in [US, EU] {
        for (argv, nothing) in [
            (&["computers", "create", "Pilot"][..], "Nothing was created"),
            (
                &["computers", "create", "Pilot", "--computer-trial"],
                "Nothing was created",
            ),
            (&["computers", "start", ID], "Nothing was started"),
        ] {
            let ran = run(argv, None, vec![me(), offers(region)]);
            let refusal = ran.refusal();
            assert!(refusal.contains(place), "{refusal}");
            assert!(refusal.contains(nothing), "{refusal}");
            assert!(
                refusal.contains(&format!("add --region {region}")),
                "{refusal}"
            );
            assert!(ran.sent().is_empty());
        }
    }
}

#[test]
fn a_terminal_is_asked_once_and_only_yes_continues() {
    for (region, place) in [US, EU] {
        for (argv, done) in [
            (&["computers", "create", "Pilot"][..], created(region)),
            (&["computers", "start", ID], started(region)),
        ] {
            let ran = run(
                argv,
                Some("yes\nyes\n"),
                vec![me(), offers(region), offers(region), done],
            );
            ran.result.as_ref().unwrap();
            assert_eq!(ran.output.matches("[y/N]").count(), 1);
            assert!(
                ran.output
                    .starts_with(&format!("This computer will run in {place}. Your code")),
                "{}",
                ran.output
            );
            assert_eq!(ran.sent().len(), 1);
            assert_eq!(ran.sent()[0].1["computeRegionOptIn"], region);
        }
        for answer in ["n\n", "\n", "", "us\n", "yes please\n"] {
            let ran = run(
                &["computers", "create", "Pilot"],
                Some(answer),
                vec![me(), offers(region)],
            );
            assert_eq!(ran.refusal(), "Nothing was created.");
            assert!(ran.sent().is_empty());
        }
    }
}

#[test]
fn an_offer_that_changes_while_deciding_stops_before_sending() {
    for ((region, place), (other, elsewhere)) in [(US, EU), (EU, US)] {
        let mut closed = listing(region);
        closed["computeOffer"]["computeRegion"] = json!(other);
        for (argv, now, words) in [
            (
                &["computers", "create", "Pilot"][..],
                listing(other),
                format!("would now run in {elsewhere}, not {place}. Nothing was created."),
            ),
            (
                &["computers", "start", ID],
                listing(other),
                format!("would now run in {elsewhere}, not {place}. Nothing was started."),
            ),
            (
                &["computers", "start", ID],
                closed,
                format!(
                    "is in {place}, and the service now runs computers only in {elsewhere}, so it cannot start. Nothing was started."
                ),
            ),
        ] {
            let ran = run(
                argv,
                Some("y\n"),
                vec![me(), offers(region), reply(200, now)],
            );
            let refusal = ran.refusal();
            assert!(refusal.contains(&words), "{refusal}");
            assert!(ran.sent().is_empty());
        }
    }
}

#[test]
fn consent_for_one_region_never_covers_the_other() {
    for ((region, place), (other, elsewhere)) in [(US, EU), (EU, US)] {
        for argv in [
            &["computers", "create", "Pilot", "--region", other][..],
            &["computers", "start", ID, "--region", other],
        ] {
            for answer in [None, Some("yes\n")] {
                let ran = run(argv, answer, vec![me(), offers(region)]);
                let refusal = ran.refusal();
                assert!(
                    refusal.contains(&format!("--region {other} agrees only to {elsewhere}")),
                    "{refusal}"
                );
                assert!(refusal.contains(&format!("would run in {place}")));
                assert!(refusal.contains(&format!("use --region {region} instead")));
                assert!(ran.sent().is_empty());
                assert!(!ran.output.contains("[y/N]"));
            }
        }
    }
}

#[test]
fn the_older_eu_flag_works_for_an_eu_offer_and_explains_itself_for_a_us_offer() {
    for flags in [
        &["--eu-compute-opt-in"][..],
        &["--computer-trial", "--eu-compute-opt-in"],
        &["--boat-trial", "--eu-compute-opt-in"],
    ] {
        let mut argv = vec!["computers", "create", "Pilot"];
        argv.extend_from_slice(flags);
        let ran = run(&argv, None, vec![me(), offers("eu"), created("eu")]);
        ran.result.as_ref().unwrap();
        assert_eq!(
            ran.sent(),
            [(
                "/api/computers",
                json!({ "name": "Pilot", "computeRegionOptIn": "eu" })
            )]
        );

        let ran = run(&argv, None, vec![me(), offers("us")]);
        let refusal = ran.refusal();
        assert!(
            refusal.contains("--eu-compute-opt-in agrees only to the EU or the UK"),
            "{refusal}"
        );
        assert!(refusal.contains("use --region us instead"), "{refusal}");
        assert!(ran.sent().is_empty());
    }
    let mixed = [
        "codewhale",
        "account",
        "computers",
        "create",
        "Pilot",
        "--eu-compute-opt-in",
        "--region",
    ];
    for region in ["us", "eu"] {
        assert!(Cli::try_parse_from(mixed.iter().copied().chain([region])).is_err());
    }
}

#[test]
fn an_unknown_or_missing_offer_creates_and_starts_nothing() {
    for (offer, words) in [
        (Value::Null, "does not offer this account"),
        (
            json!({ "available": false, "reason": "hosted_compute_coming_soon" }),
            "(hosted_compute_coming_soon)",
        ),
        (
            json!({ "available": false, "reason": "boat_offline", "computeRegion": "us" }),
            "(unrecognised cloud error)",
        ),
        (json!({ "available": true, "lane": "open" }), "did not say"),
        (
            json!({ "available": true, "computeRegion": "us-west" }),
            "did not say",
        ),
    ] {
        let mut list = listing("us");
        list["computeOffer"] = offer;
        for argv in [
            &["computers", "create", "Pilot", "--region", "us"][..],
            &["computers", "start", ID, "--region", "us"],
        ] {
            let ran = run(argv, None, vec![me(), reply(200, list.clone())]);
            let refusal = ran.refusal();
            assert!(refusal.contains(words), "{refusal}");
            assert!(refusal.contains("Nothing was"), "{refusal}");
            assert!(ran.sent().is_empty());
        }
    }
    let ran = run(
        &["computers", "create", "Pilot", "--region", "us"],
        None,
        vec![me(), Scripted::Unreachable],
    );
    assert!(ran.refusal().starts_with("Nothing was created."));
    assert!(ran.sent().is_empty());
}

#[test]
fn start_checks_the_stored_computer_against_the_offer() {
    let argv = ["computers", "start", ID, "--region", "us"];
    for (field, value, words) in [
        ("computeRegion", json!("eu"), "is in the EU or the UK"),
        ("computeRegion", Value::Null, "did not say where"),
        ("computeRegion", json!("us-west"), "did not say where"),
        (
            "ownerId",
            json!("acct-other"),
            "This account has no computer",
        ),
        (
            "id",
            json!("another-computer"),
            "This account has no computer",
        ),
    ] {
        let mut list = listing("us");
        list["computers"][0]["placementRegion"] = json!("us");
        list["computers"][0][field] = value;
        let ran = run(&argv, None, vec![me(), reply(200, list)]);
        let refusal = ran.refusal();
        assert!(refusal.contains(words), "{refusal}");
        assert!(refusal.contains("Nothing was started"), "{refusal}");
        assert!(ran.sent().is_empty());
    }
}

#[test]
fn start_never_assumes_a_missing_region_even_for_an_older_computer() {
    let mut list = listing("us");
    let mut machine = computer(ID, "suspended");
    machine["lane"] = json!("seat");
    machine["placementRegion"] = json!("us");
    machine["consentRequired"] = json!(false);
    list["computers"][0] = machine;
    for flags in [&[][..], &["--region", "us"]] {
        let mut argv = vec!["computers", "start", ID];
        argv.extend_from_slice(flags);
        let ran = run(&argv, Some("y\n"), vec![me(), reply(200, list.clone())]);
        let refusal = ran.refusal();
        assert!(refusal.contains("did not say where"), "{refusal}");
        assert!(refusal.contains("Nothing was started."), "{refusal}");
        assert!(ran.output.is_empty());
        assert!(ran.sent().is_empty());
    }
}

#[test]
fn start_needs_an_affirmative_answer_before_spending_computer_time() {
    for (region, _) in [US, EU] {
        for answer in ["n\n", "\n", "", "us\n", "yes please\n"] {
            let ran = run(
                &["computers", "start", ID],
                Some(answer),
                vec![me(), offers(region)],
            );
            assert!(ran.output.contains("uses computer time"));
            assert_eq!(ran.refusal(), "Nothing was started.");
            assert!(ran.sent().is_empty());
        }
    }
}

#[test]
fn start_and_pause_post_json_objects() {
    let transport =
        transport::ReqwestTransport::new(Url::parse(DEFAULT_API_BASE).unwrap()).unwrap();
    for (action, mut ran, body) in [
        (
            "start",
            run(
                &["computers", "start", ID, "--region", "us"],
                None,
                vec![me(), offers("us"), started("us")],
            ),
            json!({ "computeRegionOptIn": "us" }),
        ),
        (
            "pause",
            run(
                &["computers", "pause", ID],
                None,
                vec![reply(200, json!({ "computer": saved("us") }))],
            ),
            json!({}),
        ),
    ] {
        ran.result.unwrap();
        let (request, _) = transport
            .prepare(ran.requests.pop().unwrap(), None)
            .unwrap();
        assert_eq!(request.method(), reqwest::Method::POST);
        assert_eq!(
            request.url().path(),
            format!("/api/computers/{ID}/{action}")
        );
        assert_eq!(
            request.headers()[reqwest::header::CONTENT_TYPE],
            "application/json"
        );
        let bytes = request.body().unwrap().as_bytes().unwrap();
        assert_eq!(serde_json::from_slice::<Value>(bytes).unwrap(), body);
    }
}

#[test]
fn a_reply_that_does_not_confirm_the_request_is_never_reported_as_done() {
    let wrong = |region: &str, changes: Value| {
        let mut machine = saved(region);
        for (field, value) in changes.as_object().unwrap() {
            machine[field] = value.clone();
        }
        machine
    };
    for (status, body) in [
        (
            201,
            json!({ "computer": wrong("us", json!({ "ownerId": "acct-other" })) }),
        ),
        (201, json!({ "computer": saved("eu") })),
        (201, json!({ "computer": wrong("us", json!({ "id": "" })) })),
        (201, json!({ "computer": computer(ID, "suspended") })),
        (201, json!({})),
        (202, json!({ "computer": saved("us") })),
        (204, json!({})),
    ] {
        let ran = run(
            &["computers", "create", "Pilot", "--region", "us"],
            None,
            vec![me(), offers("us"), reply(status, body)],
        );
        let refusal = ran.refusal();
        assert!(refusal.contains("may already exist"), "{refusal}");
        assert!(refusal.contains("computers list"), "{refusal}");
        assert!(!ran.output.contains("Saved Computer identity"));
        assert!(!ran.output.contains("Computer:"));
        assert_eq!(ran.sent().len(), 1);
    }
    let on = json!({ "status": "running" });
    for (status, body, words) in [
        (
            200,
            json!({ "computer": wrong("us", json!({ "status": "running", "id": "another" })) }),
            "a different computer",
        ),
        (
            200,
            json!({ "computer": wrong("us", json!({ "status": "running", "ownerId": "acct-other" })) }),
            "another account",
        ),
        (
            200,
            json!({ "computer": wrong("eu", on.clone()) }),
            "a different region",
        ),
        (
            200,
            json!({ "computer": saved("us") }),
            "its status is suspended",
        ),
        (
            200,
            json!({ "computer": wrong("us", json!({ "status": "creating" })), "queued": false }),
            "its status is creating",
        ),
        (
            200,
            json!({ "computer": wrong("us", json!({ "status": "failed" })), "started": false }),
            "its status is failed",
        ),
        (
            200,
            json!({ "computer": wrong("us", on), "started": false }),
            "does not say the computer started",
        ),
        (
            202,
            json!({ "computer": saved("us") }),
            "its status is suspended",
        ),
        (
            202,
            json!({ "computer": wrong("us", json!({ "status": "running" })) }),
            "does not confirm the queued start",
        ),
    ] {
        let ran = run(
            &["computers", "start", ID, "--region", "us"],
            None,
            vec![me(), offers("us"), reply(status, body)],
        );
        let refusal = ran.refusal();
        assert!(refusal.contains("did not confirm this start"), "{refusal}");
        assert!(refusal.contains(&format!("show {ID}")), "{refusal}");
        assert!(refusal.contains(words), "{refusal}");
        assert!(!ran.output.contains("Status:"));
        assert_eq!(ran.sent().len(), 1);
    }
}

#[test]
fn a_queued_start_keeps_its_own_message() {
    let mut machine = saved("us");
    machine["startQueueReason"] = json!("active_limit");
    for started in [json!(null), json!(false)] {
        let ran = run(
            &["computers", "start", ID, "--region", "us"],
            None,
            vec![
                me(),
                offers("us"),
                reply(
                    202,
                    json!({ "computer": machine, "queued": true, "started": started }),
                ),
            ],
        );
        ran.result.as_ref().unwrap();
        assert!(
            ran.output
                .contains("Computer start queued.\nReason: active_limit\n")
        );
        assert!(ran.output.contains("Status: suspended"));
    }
}

fn create_and_start() -> [(Vec<&'static str>, Scripted); 2] {
    [
        (
            vec!["computers", "create", "Pilot", "--region", "us"],
            offers("us"),
        ),
        (
            vec!["computers", "start", ID, "--region", "us"],
            offers("us"),
        ),
    ]
}

#[test]
fn a_lost_answer_is_unknown_and_is_not_sent_again() {
    for lost in 0..5 {
        for (argv, read) in create_and_start() {
            let answer = match lost {
                0 => Scripted::Unreachable,
                1 => reply(504, json!({ "code": "gateway_timeout" })),
                2 => reply(503, json!({ "code": "computer_vm_capacity_unavailable" })),
                3 => reply(409, json!({ "code": "computer_vm_outcome_unknown" })),
                _ => Scripted::Reply(CloudResponse {
                    status: 200,
                    body: b"{".to_vec(),
                    retry_after: None,
                }),
            };
            let ran = run(&argv, None, vec![me(), read, answer, created("us")]);
            let refusal = ran.refusal();
            assert!(refusal.contains("did not confirm"), "{refusal}");
            assert!(refusal.contains("Check `codewhale account computers"));
            assert_eq!(ran.sent().len(), 1);
            assert!(!ran.output.contains("Computer:"));
        }
    }
}

#[test]
fn a_refused_sign_in_is_unknown_and_is_not_sent_again() {
    for code in ["access_token_expired", "computer_provider_unavailable"] {
        for (argv, read) in create_and_start() {
            let refused = reply(401, json!({ "code": code }));
            let ran = run(&argv, None, vec![me(), read, refused, me(), created("us")]);
            let refusal = ran.refusal();
            assert!(
                refusal.contains(if argv[1] == "create" {
                    "it may already exist. Check `codewhale account computers list`"
                } else {
                    "may already be starting. Check `codewhale account computers show"
                }),
                "{refusal}"
            );
            assert!(!refusal.contains("Nothing was"), "{refusal}");
            assert_eq!(ran.sent().len(), 1);
        }
    }
}

#[test]
fn an_expired_sign_in_is_renewed_before_the_request_is_sent() {
    let expired = || reply(401, json!({ "code": "access_token_expired" }));
    for (argv, read) in create_and_start() {
        let done = if argv[1] == "create" {
            created("us")
        } else {
            started("us")
        };
        let renewed = reply(
            200,
            auth_json("renewed-access", "renewed-refresh", "acct-123"),
        );
        let ran = run(&argv, None, vec![expired(), renewed, me(), read, done]);
        ran.result.as_ref().unwrap();
        let last = ran.requests.last().unwrap();
        assert_eq!(last.method, HttpMethod::Post);
        assert_eq!(last.bearer.as_deref(), Some("renewed-access"));
    }
}

#[test]
fn a_pause_without_a_clear_answer_says_the_computer_may_still_run() {
    for answer in [
        Scripted::Unreachable,
        reply(503, json!({ "code": "gateway_timeout" })),
    ] {
        let ran = run(&["computers", "pause", ID], None, vec![answer]);
        let refusal = ran.refusal();
        assert!(refusal.contains("did not confirm this pause"), "{refusal}");
        assert!(
            refusal.contains("may still be running")
                && refusal.contains(&format!("computers show {ID}")),
            "{refusal}"
        );
        assert_eq!(ran.requests.len(), 1);
    }
    let refused = reply(409, json!({ "code": "computer_not_running" }));
    let ran = run(&["computers", "pause", ID], None, vec![refused]);
    assert!(!ran.refusal().contains("may still be running"));
}

fn unreadable() -> Scripted {
    Scripted::Reply(CloudResponse {
        status: 200,
        body: b"{".to_vec(),
        retry_after: None,
    })
}

#[test]
fn a_pause_still_being_confirmed_or_unreadable_says_the_computer_may_still_run() {
    for (answer, words) in [
        (
            reply(409, json!({ "code": "computer_vm_cleanup_pending" })),
            "still confirming this stop",
        ),
        (
            reply(409, json!({ "code": "computer_vm_usage_pending" })),
            "still confirming this stop",
        ),
        (unreadable(), "did not confirm this pause"),
    ] {
        let ran = run(&["computers", "pause", ID], None, vec![answer]);
        let refusal = ran.refusal();
        for words in [
            words,
            "may still be running and using computer time",
            &format!("Check `codewhale account computers show {ID}`"),
        ] {
            assert!(refusal.contains(words), "{refusal}");
        }
        assert_eq!(ran.requests.len(), 1);
    }
}

#[test]
fn a_start_refused_while_a_stop_is_pending_does_not_claim_it_may_be_starting() {
    let refused = reply(409, json!({ "code": "computer_vm_cleanup_pending" }));
    let ran = run(
        &["computers", "start", ID, "--region", "us"],
        None,
        vec![me(), offers("us"), refused],
    );
    assert!(!ran.refusal().contains("may already"), "{}", ran.refusal());
}

const DELETE: [&str; 4] = ["computers", "delete", ID, "--discard-files"];

#[test]
fn a_delete_without_a_clear_answer_is_unknown_and_is_not_sent_again() {
    let deleted = || reply(200, json!({ "deleted": true, "computerId": ID }));
    for answer in [
        Scripted::Unreachable,
        reply(503, json!({ "code": "gateway_timeout" })),
        reply(401, json!({ "code": "access_token_expired" })),
        reply(409, json!({ "code": "computer_vm_cleanup_pending" })),
        reply(409, json!({ "code": "computer_vm_usage_pending" })),
        reply(409, json!({ "code": "computer_delete_unconfirmed" })),
        reply(200, json!({ "deleted": false, "computerId": ID })),
        reply(200, json!({ "deleted": true, "computerId": "computer-2" })),
        unreadable(),
    ] {
        let ran = run(&DELETE, None, vec![me(), answer, me(), deleted()]);
        let refusal = ran.refusal();
        for words in [
            "did not confirm this deletion",
            "may already be deleted",
            "may still be running",
            "Check `codewhale account computers list`",
        ] {
            assert!(refusal.contains(words), "{refusal}");
        }
        assert_eq!(ran.sent().len(), 1);
        assert!(!ran.output.contains("Deleted Computer"));
    }
}

#[test]
fn a_refused_delete_stays_a_plain_refusal() {
    let refused = reply(409, json!({ "code": "computer_files_discard_required" }));
    let ran = run(&DELETE, None, vec![me(), refused]);
    assert!(!ran.refusal().contains("may already"), "{}", ran.refusal());
    assert_eq!(ran.sent().len(), 1);
    let ran = run(&DELETE, None, vec![Scripted::Unreachable]);
    assert!(
        ran.refusal().starts_with("Nothing was deleted."),
        "{}",
        ran.refusal()
    );
    assert!(ran.sent().is_empty());
}

#[test]
fn an_expired_sign_in_is_renewed_before_a_delete_is_sent() {
    let ran = run(
        &DELETE,
        None,
        vec![
            reply(401, json!({ "code": "access_token_expired" })),
            reply(
                200,
                auth_json("renewed-access", "renewed-refresh", "acct-123"),
            ),
            me(),
            reply(200, json!({ "deleted": true, "computerId": ID })),
        ],
    );
    ran.result.as_ref().unwrap();
    let last = ran.requests.last().unwrap();
    assert_eq!(last.method, HttpMethod::Delete);
    assert_eq!(last.bearer.as_deref(), Some("renewed-access"));
}

#[test]
fn refusals_from_the_service_are_plain_and_final() {
    for (status, code, words) in [
        (
            422,
            "computer_vm_eu_opt_in_required",
            &[
                "the EU or the UK",
                "nothing was created or started",
                "--region eu",
            ][..],
        ),
        (
            422,
            "computer_vm_region_opt_in_required",
            &[
                "the United States",
                "nothing was created or started",
                "--region us",
            ],
        ),
        (
            409,
            "computer_region_mismatch",
            &[
                "not in the region",
                "nothing was created or started",
                "computers list",
            ],
        ),
        (
            409,
            "computer_host_unavailable",
            &[
                "no longer runs computers where this one is",
                "computers create NAME",
            ],
        ),
    ] {
        for (argv, read) in create_and_start() {
            let ran = run(
                &argv,
                None,
                vec![
                    me(),
                    read,
                    reply(
                        status,
                        json!({ "code": code, "message": "untrusted server text" }),
                    ),
                    created("us"),
                ],
            );
            let refusal = ran.refusal();
            for word in words {
                assert!(refusal.contains(word), "{refusal}");
            }
            assert!(!refusal.contains(code), "{refusal}");
            assert!(!refusal.contains("untrusted server text"));
            assert!(!refusal.contains("may already"), "{refusal}");
            assert_eq!(ran.sent().len(), 1);
        }
    }
}

fn sign_in_as_someone_else(secrets: &Secrets) {
    AccountSessionStore::new(secrets.clone(), Some("default"), DEFAULT_API_BASE)
        .save(auth("other-access", "other-refresh", "acct-other"))
        .unwrap();
}

struct SwitchingTransport {
    inner: ScriptedTransport,
    secrets: Secrets,
    during: usize,
}

impl CloudTransport for SwitchingTransport {
    fn execute(&self, request: CloudRequest) -> Result<CloudResponse> {
        let reply = self.inner.execute(request)?;
        if self.inner.requests().len() == self.during {
            sign_in_as_someone_else(&self.secrets);
        }
        Ok(reply)
    }
}

struct SwitchingAnswer(Secrets, &'static [u8]);

impl Read for SwitchingAnswer {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.1.read(buffer)
    }
}

impl io::BufRead for SwitchingAnswer {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        sign_in_as_someone_else(&self.0);
        Ok(self.1)
    }

    fn consume(&mut self, amount: usize) {
        self.1 = &self.1[amount..];
    }
}

#[test]
fn an_account_change_stops_the_request_or_leaves_it_unconfirmed() {
    for (during, sent) in [(2, 0), (3, 1)] {
        for (argv, read) in create_and_start() {
            let done = if argv[1] == "create" {
                created("us")
            } else {
                started("us")
            };
            let secrets = signed_in();
            let transport = SwitchingTransport {
                inner: ScriptedTransport::new(vec![me(), read, done]),
                secrets: secrets.clone(),
                during,
            };
            let (result, output) = run_from(&argv, None, &secrets, &transport);
            let refusal = chain(&result.unwrap_err());
            assert!(
                refusal.contains("The signed-in account changed"),
                "{refusal}"
            );
            assert_eq!(refusal.contains("did not confirm"), sent == 1, "{refusal}");
            assert!(!output.contains("Computer:"));
            let requests = transport.inner.requests();
            assert_eq!(requests.len(), 2 + sent);
            assert!(
                requests
                    .iter()
                    .all(|request| request.bearer.as_deref() == Some("access-secret"))
            );
        }
    }
    let secrets = signed_in();
    let transport = ScriptedTransport::new(vec![me(), offers("us")]);
    let (result, _) = run_from(
        &["computers", "create", "Pilot"],
        Some(&mut SwitchingAnswer(secrets.clone(), b"yes\n")),
        &secrets,
        &transport,
    );
    let refusal = chain(&result.unwrap_err());
    assert!(refusal.starts_with("Nothing was created."), "{refusal}");
    assert!(refusal.contains("The signed-in account changed"));
    assert_eq!(transport.requests().len(), 2);
}

#[test]
fn list_and_show_say_where_each_computer_runs_and_leave_json_alone() {
    let mut unknown = computer("computer-2", "suspended");
    unknown["placementRegion"] = json!("us");
    let list = json!({ "computers": [saved("us"), saved("eu"), unknown] });
    let ran = run(&["computers", "list"], None, vec![reply(200, list.clone())]);
    ran.result.as_ref().unwrap();
    let places: Vec<_> = ran
        .output
        .lines()
        .filter_map(|line| line.strip_prefix("Runs in: "))
        .collect();
    assert_eq!(
        places,
        [
            "the United States",
            "the EU or the UK",
            "not stated by the service"
        ]
    );
    assert_eq!(
        ran.output.matches("Workspace data region: us-west").count(),
        3
    );

    let shown = json!({ "computer": saved("us") });
    let ran = run(
        &["computers", "show", ID],
        None,
        vec![reply(200, shown.clone())],
    );
    assert!(ran.output.contains("Runs in: the United States\n"));

    for (argv, served) in [
        (&["computers", "list", "--json"][..], list),
        (&["computers", "show", ID, "--json"], shown),
    ] {
        let ran = run(argv, None, vec![reply(200, served.clone())]);
        assert_eq!(serde_json::from_str::<Value>(&ran.output).unwrap(), served);
        assert_eq!(ran.requests.len(), 1);
    }
}

#[test]
fn usage_receipts_still_read_the_older_trial_shape() {
    let usage = json!({
        "computerId": ID, "provider": "boat", "meter": "provider_billable_seconds",
        "trialLimitSeconds": 7200, "usedSeconds": 360, "remainingSeconds": 6840,
        "customerChargeDollars": 0,
        "receipts": [{ "operationId": "operation-1", "seconds": 360 }]
    });
    let ran = run(
        &["computers", "usage", ID, "--json"],
        None,
        vec![reply(200, usage.clone())],
    );
    assert_eq!(serde_json::from_str::<Value>(&ran.output).unwrap(), usage);
    assert_eq!(ran.requests[0].path, format!("/api/computers/{ID}/usage"));
    assert!(ran.requests[0].body.is_none());
}

fn running(region: Value) -> Value {
    let mut machine = saved("us");
    machine["computeRegion"] = region;
    machine["status"] = json!("running");
    machine
}

fn thread() -> Scripted {
    reply(
        200,
        json!({ "thread": { "id": "thread-1", "userId": "acct-123", "computerId": ID } }),
    )
}

fn bound(result: Value) -> Scripted {
    reply(
        200,
        json!({ "threadId": "thread-1", "computerId": ID, "state": "bound",
            "runtimeThreadId": "runtime-1", "result": result }),
    )
}

fn history() -> Scripted {
    bound(json!({
        "thread": { "id": "runtime-1" },
        "turns": [{ "id": "turn-1", "thread_id": "runtime-1", "status": "in_progress" }],
        "items": []
    }))
}

#[test]
fn a_us_computer_takes_a_conversation_with_any_configured_provider() {
    for (provider, model) in [("deepseek", "deepseek-flash"), ("opencode-go", "glm-5.2")] {
        for region in [&[][..], &["--region", "us"]] {
            let transport = ScriptedTransport::new(vec![
                me(),
                reply(200, json!({ "computers": [running(json!("us"))] })),
                reply(200, json!({ "computer": running(json!("us")) })),
                thread(),
                bound(json!({})),
                history(),
                bound(json!({})),
                bound(json!({ "turn": {
                    "id": "turn-2", "thread_id": "runtime-1", "status": "queued"
                } })),
            ]);
            let mut argv = vec!["session", "fix the build"];
            argv.extend_from_slice(region);
            let (result, output) =
                run_with_model((provider, model), &argv, None, &signed_in(), &transport);
            result.unwrap();
            assert!(output.contains("Runs in: the United States\n"), "{output}");
            assert!(!output.contains(MODEL_KEY));
            let requests = transport.requests();
            assert_eq!(requests.len(), 8);
            assert_eq!(body_of(&requests[3])["modelProvider"], provider);
            assert_eq!(body_of(&requests[3])["model"], model);
            assert_eq!(body_of(&requests[4]), json!({ "computerId": ID }));
            let connect = &body_of(&requests[6])["operation"];
            assert_eq!(connect["kind"], "key");
            assert_eq!(connect["request"]["provider"], provider);
            assert_eq!(connect["request"]["key"], MODEL_KEY);
            let turn = &body_of(&requests[7])["operation"];
            assert_eq!(turn["kind"], "turn");
            assert_eq!(turn["request"]["model_provider"], provider);
        }
    }
}

#[test]
fn a_conversation_with_a_named_region_sends_nothing_anywhere_else() {
    for (agreed, runs_in, words) in [
        ("us", json!("eu"), "this computer runs in the EU or the UK"),
        ("eu", json!("us"), "this computer runs in the United States"),
        ("us", Value::Null, "did not say where this computer runs"),
    ] {
        let ran = run(
            &["session", "--computer", ID, "--region", agreed, "task"],
            None,
            vec![me(), reply(200, json!({ "computer": running(runs_in) }))],
        );
        let refusal = ran.refusal();
        assert!(refusal.contains(words), "{refusal}");
        assert!(refusal.contains("Nothing was sent"), "{refusal}");
        assert!(ran.sent().is_empty());
    }
}

#[test]
fn a_stopped_computer_names_a_next_step_that_can_work() {
    let mut closed = saved("eu");
    closed["actions"] =
        json!({ "start": { "allowed": false, "reason": "computer_host_unavailable" } });
    let mut waiting = saved("us");
    waiting["actions"] = json!({ "start": { "allowed": false, "reason": "allowance_exhausted" } });
    for (machine, words, wrong) in [
        (
            saved("us"),
            format!("`codewhale account computers start {ID}`"),
            "--computer ID",
        ),
        (
            waiting,
            format!("`codewhale account computers start {ID}`"),
            "--computer ID",
        ),
        (
            closed,
            "cannot start again. `codewhale account computers list` shows your others, and `codewhale dispatch --computer ID \"your task\"` starts".to_string(),
            "computers start",
        ),
    ] {
        let ran = run(
            &["session", "--computer", ID, "task"],
            None,
            vec![me(), reply(200, json!({ "computer": machine }))],
        );
        let refusal = ran.refusal();
        assert!(refusal.contains(&words), "{refusal}");
        assert!(!refusal.contains(wrong), "{refusal}");
        assert!(ran.sent().is_empty());
    }
}

#[test]
fn reading_and_stopping_a_conversation_never_need_a_region() {
    for flags in [&[][..], &["--region", "us"]] {
        let mut argv = vec!["session", "--thread", "thread-1", "--stop"];
        argv.extend_from_slice(flags);
        let ran = run(
            &argv,
            None,
            vec![
                me(),
                thread(),
                reply(200, json!({ "computer": running(json!("eu")) })),
                bound(json!({})),
                history(),
                bound(json!({ "id": "turn-1", "thread_id": "runtime-1" })),
            ],
        );
        ran.result.as_ref().unwrap();
        assert_eq!(ran.sent()[1].1["operation"]["kind"], "stop");
        assert!(ran.output.contains("Runs in: the EU or the UK"));
    }
    let ran = run(
        &["session", "--thread", "thread-1", "--json"],
        None,
        vec![
            me(),
            thread(),
            reply(200, json!({ "computer": running(json!("us")) })),
            bound(json!({})),
            history(),
        ],
    );
    ran.result.as_ref().unwrap();
    let receipt: Value = serde_json::from_str(&ran.output).unwrap();
    let mut keys: Vec<_> = receipt.as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "computerId",
            "operationKey",
            "result",
            "runtimeThreadId",
            "threadId"
        ]
    );
}

#[test]
fn agent_work_refuses_a_us_offer_and_points_at_an_earlier_send() {
    let mut recovery = LAUNCH_ARGV[2..].to_vec();
    recovery.extend(["--recovery-from", "workspace-1"]);
    let work = format!("`codewhale account agents work-status {WORK_ID}`");
    let any = "`codewhale dispatch --show ID`";
    for (argv, check) in [
        (&QUOTE_ARGV[2..], work.as_str()),
        (&LAUNCH_ARGV[2..], &work),
        (&recovery, &work),
        (
            &[
                "agents",
                "dispatch",
                "task",
                "--yes",
                "--confirm-eu-compute",
            ],
            any,
        ),
        (&["agents", "dispatch", "task"], any),
    ] {
        let ran = run(argv, None, vec![offers("us")]);
        let refusal = ran.refusal();
        assert_eq!(
            refusal,
            format!(
                "Agent Work can only run in the EU or the UK, and this account's cloud computers now run in the United States, so this request was not sent. If you sent it before that change, check it with {check}. For a new task, use `codewhale dispatch \"your task\"` on a running cloud computer."
            )
        );
        assert_eq!(ran.requests.len(), 1);
        assert!(ran.sent().is_empty());
        assert!(ran.output.is_empty());
    }
}

#[test]
fn agent_work_dispatch_asks_about_the_eu_and_rechecks_the_offer_before_launching() {
    for (answer, now, launches) in [
        ("y\n", "eu", true),
        ("y\n", "us", false),
        ("n\n", "eu", false),
    ] {
        let secrets = signed_in();
        let mut item = work_item("queued");
        item["id"] = json!(WORK_ID);
        let transport = ScriptedTransport::new(vec![
            Scripted::Reply(work_message("actionable", json!({}), item)),
            offers("eu"),
            reply(200, work_run("queued")),
            agents_step(),
            projects_step(),
            reply(200, work_offer()),
            reply(200, work_quote()),
            offers(now),
            reply(200, work_run("queued")),
            agents_step(),
            projects_step(),
            reply(201, cloud_session()),
        ]);
        let client = CloudClient::new(&transport, &secrets, "default", DEFAULT_API_BASE);
        let mut output = Vec::new();
        let result = work::dispatch(
            &client,
            &mut output,
            &serde_json::from_value(agent("agent-1", "Whale")).unwrap(),
            "Fix the build",
            None,
            work::DispatchOptions {
                seconds: Some(300),
                operation_key: "launch-1",
                message_id: "message-1",
                yes: false,
                confirm_eu_compute: false,
                interactive: true,
            },
            &mut || Ok(answer.to_string()),
        );
        let output = String::from_utf8(output).unwrap();
        assert_eq!(
            output
                .matches("on a new cloud computer in the EU or the UK?")
                .count(),
            1
        );
        let requests = transport.requests();
        assert_eq!(
            requests
                .iter()
                .any(|request| request.path == "/api/cloud-sessions"),
            launches
        );
        if launches {
            result.unwrap();
        } else if now == "us" {
            assert!(chain(&result.unwrap_err()).contains("so this request was not sent"));
        } else {
            assert!(chain(&result.unwrap_err()).contains("Nothing started"));
        }
    }
}

#[test]
fn agent_work_keeps_working_when_no_offer_names_a_region() {
    for list in [json!({ "computers": [] }), listing("eu")] {
        let ran = run(
            &LAUNCH_ARGV[2..],
            None,
            vec![
                reply(200, list),
                reply(200, work_run("running")),
                reply(200, cloud_session()),
            ],
        );
        ran.result.as_ref().unwrap();
        assert_eq!(ran.sent()[0].0, "/api/cloud-sessions");
        assert_eq!(ran.sent()[0].1["customerEuPlacementConsent"], true);
    }
}

#[test]
fn only_a_start_a_pause_a_delete_or_a_launch_may_take_ten_minutes() {
    let transport =
        transport::ReqwestTransport::new(Url::parse(DEFAULT_API_BASE).unwrap()).unwrap();
    let start = format!("/api/computers/{ID}/start");
    let pause = format!("/api/computers/{ID}/pause");
    let computer = format!("/api/computers/{ID}");
    for (method, path, limit) in [
        (HttpMethod::Post, start.as_str(), Some(600)),
        (HttpMethod::Post, "/api/cloud-sessions", Some(600)),
        (HttpMethod::Get, start.as_str(), None),
        (HttpMethod::Post, pause.as_str(), Some(600)),
        (HttpMethod::Delete, computer.as_str(), Some(600)),
        (HttpMethod::Get, computer.as_str(), None),
        (HttpMethod::Delete, pause.as_str(), None),
        (HttpMethod::Post, "/api/computers", None),
        (HttpMethod::Post, "/api/computers/a/b/start", None),
    ] {
        let request = CloudRequest {
            method,
            path: path.to_string(),
            bearer: None,
            body: None,
        };
        let (request, _) = transport.prepare(request, None).unwrap();
        assert_eq!(
            request.timeout().copied(),
            limit.map(Duration::from_secs),
            "{path}"
        );
    }
}

#[test]
fn help_names_both_places_and_what_a_start_does() {
    for argv in [
        &["codewhale", "account", "computers", "create", "--help"][..],
        &["codewhale", "account", "computers", "start", "--help"],
        &["codewhale", "account", "session", "--help"],
        &["codewhale", "dispatch", "--help"],
    ] {
        let help = Cli::try_parse_from(argv).unwrap_err().to_string();
        for words in ["--region", "The United States", "The EU or the UK"] {
            assert!(help.contains(words), "missing {words:?} in:\n{help}");
        }
    }
    let start = ["codewhale", "account", "computers", "start"];
    let help = Cli::try_parse_from(start.iter().copied().chain(["--help"]))
        .unwrap_err()
        .to_string();
    let help = help.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(help.contains("does not stop the computer"), "{help}");
    assert!(help.contains("asks once"), "{help}");
    assert!(Cli::try_parse_from(start.iter().copied().chain([ID, "--region", "ap"])).is_err());
}
