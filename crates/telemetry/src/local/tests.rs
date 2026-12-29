use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::ledger::{Day, IN_FLIGHT_STALE_MS, Ledger, SERVICE_FAILURE_THRESHOLD};
use super::schema::*;
use super::send::{self, Kind};
use super::session::Session;
use super::store::{self, Stored, Wait};
use super::{Local, ToolEnd, TurnReport, feature_for_tool};
use crate::buffer;
use crate::client::{self, SendOutcome};
use crate::counters::TurnOutcome;
use crate::event::{ExitClass, Os, SessionSource, Surface};

const VECTORS: &str = include_str!("../../tests/golden/ledger-vectors.json");
const GOLDEN_V7: &str = include_str!("../../tests/golden/v7.json");
const VERSION: &str = "0.10.6";

fn day(value: &str) -> Day {
    value.parse().expect("a day")
}

fn text<'a>(step: &'a Value, key: &str) -> &'a str {
    step[key]
        .as_str()
        .unwrap_or_else(|| panic!("{key} in {step}"))
}

fn surface_of(step: &Value) -> Surface {
    Surface::parse(text(step, "surface")).expect("surface")
}

fn class_of(step: &Value) -> RunClass {
    RunClass::parse(text(step, "runClass")).expect("run class")
}

#[test]
fn ledger_reproduces_the_reference_vectors() {
    let vectors: Vec<Value> = serde_json::from_str(VECTORS).expect("vectors parse");
    assert_eq!(vectors.len(), 7);
    let mut sends_checked = 0u64;
    for vector in &vectors {
        let name = text(vector, "name");
        let mut ledger = Ledger::new(vector["preexisting"].as_bool().expect("preexisting"));
        let mut sends = vector["sends"].as_array().expect("sends").iter();
        for step in vector["steps"].as_array().expect("steps") {
            match text(step, "op") {
                "active" => {
                    ledger.mark_active(
                        surface_of(step),
                        Level::parse(text(step, "level")).expect("level"),
                        class_of(step),
                        day(text(step, "day")),
                    );
                }
                "feature" => {
                    ledger.mark_feature(
                        surface_of(step),
                        class_of(step),
                        Feature::parse(text(step, "feature")).expect("feature"),
                        day(text(step, "day")),
                    );
                }
                "stage" => {
                    ledger.mark_stage(
                        surface_of(step),
                        class_of(step),
                        Stage::parse(text(step, "stage")).expect("stage"),
                        step["nowSec"].as_i64().expect("nowSec"),
                        day(text(step, "day")),
                    );
                }
                "failedTurn" => ledger.note_failed_turn(class_of(step)),
                "feedback" => ledger.add_feedback(
                    surface_of(step),
                    Prompt::parse(text(step, "prompt")).expect("prompt"),
                    Answer::parse(text(step, "answer")).expect("answer"),
                    step["reason"].as_str().and_then(Reason::parse),
                    day(text(step, "day")),
                ),
                "send" => {
                    let expected = sends.next().expect("an expected send");
                    let mark = sends_checked + 1;
                    let events = ledger.take_pending(
                        surface_of(step),
                        day(text(step, "today")),
                        mark,
                        usize::MAX,
                        Some(mark),
                        (true, true),
                    );
                    let health = ledger.take_health();
                    assert_eq!(
                        serde_json::to_value(&events).expect("events"),
                        expected["events"],
                        "{name}: events of the send on {}",
                        text(step, "today")
                    );
                    let health_event = health.map(|counters| {
                        serde_json::to_value(LocalEvent::ClientHealth { counters }).expect("health")
                    });
                    assert_eq!(
                        health_event.unwrap_or(Value::Null),
                        expected["health"],
                        "{name}: health of the send on {}",
                        text(step, "today")
                    );
                    if step["ok"].as_bool().expect("ok") {
                        ledger.acknowledge_mark(mark);
                        if let Some(sent) = health {
                            ledger.clear_health(&sent);
                        }
                    } else {
                        ledger.release_mark(mark);
                    }
                    sends_checked += 1;
                }
                other => panic!("unknown op {other}"),
            }
        }
        assert!(sends.next().is_none(), "{name}: every expected send ran");
        let last = &vector["final"];
        assert_eq!(
            serde_json::to_value(&ledger.tracks).expect("tracks"),
            last["tracks"],
            "{name}"
        );
        assert_eq!(
            serde_json::to_value(&ledger.features).expect("features"),
            last["features"],
            "{name}"
        );
        assert_eq!(
            ledger.pending.len() as u64,
            last["pending"].as_u64().expect("pending"),
            "{name}"
        );
        assert_eq!(
            serde_json::to_value(ledger.health).expect("health"),
            last["health"],
            "{name}"
        );
    }
    assert_eq!(sends_checked, 20);
}

fn maximal_batch() -> LocalBatch {
    LocalBatch::fixed(
        Surface::Tui,
        VERSION,
        "2026-12-20T12:00:00Z",
        "6f1d2c3a-4b5e-4f60-8a71-92b3c4d5e6f7",
        Os::Macos,
        LocalEvent::sample_all(),
    )
}

#[test]
fn golden_payload_v7() {
    let batch = maximal_batch();
    assert!(batch.is_bounded());
    let names: BTreeSet<&str> = batch.events().iter().map(LocalEvent::name).collect();
    assert_eq!(names.len(), 8, "one of every event this client can send");
    let mut rendered = serde_json::to_string_pretty(&batch).expect("serialize");
    rendered.push('\n');
    if std::env::var("CODEWHALE_BLESS_TELEMETRY_GOLDEN").as_deref() == Ok("1") {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/v7.json");
        std::fs::write(&path, &rendered).expect("write golden");
        return;
    }
    assert_eq!(
        rendered, GOLDEN_V7,
        "the schema 7 payload changed; the collector contract must change with it"
    );
    let parsed: LocalBatch = serde_json::from_str(GOLDEN_V7).expect("golden parses back");
    assert_eq!(parsed, batch);
}

#[test]
fn the_envelope_holds_exactly_the_contract_keys_and_constants() {
    let batch = LocalBatch::new(Surface::Exec, VERSION.to_string(), LocalEvent::sample_all());
    let value = serde_json::to_value(&batch).expect("serialize");
    let keys: BTreeSet<&str> = value
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    let declared: BTreeSet<&str> = LocalBatch::FIELDS.iter().copied().collect();
    assert_eq!(keys.len(), 12);
    assert_eq!(keys, declared);
    assert_eq!(value["schema_version"], 7);
    assert_eq!(value["notice_version"], 9);
    assert_eq!(value["git_sha"], Value::Null);
    assert_eq!(value["arch"], "other");
    assert_eq!(value["libc"], "none");
    assert_eq!(value["tty"], false);
    assert_eq!(value["surface"], "exec");
    assert_eq!(
        value["os"],
        crate::envelope::current_os().as_str(),
        "the operating system is the real one"
    );
    let first = value["install_id"].as_str().expect("id").to_string();
    let again = LocalBatch::new(Surface::Exec, VERSION.to_string(), Vec::new());
    let second = serde_json::to_value(&again).expect("serialize")["install_id"]
        .as_str()
        .expect("id")
        .to_string();
    assert_ne!(first, second, "every request carries a fresh random value");
    for id in [first, second] {
        let parsed = uuid::Uuid::parse_str(&id).expect("a uuid");
        assert_eq!(parsed.get_version(), Some(uuid::Version::Random));
    }
}

#[test]
fn event_counter_keys_match_the_contract_lists() {
    assert_eq!(OutcomeCounters::FIELDS.len(), 37);
    assert_eq!(ModelOutcomeCounters::FIELDS.len(), 12);
    assert_eq!(PickerCounters::FIELDS, ["opens", "selections"]);
    assert_eq!(
        HealthCounters::FIELDS,
        [
            "flush_ok",
            "flush_failed",
            "events_dropped",
            "spools_recovered",
            "spools_expired",
            "reports_expired",
            "restart_loop_suppressed",
        ]
    );
    let spell = |values: Vec<&'static str>| values.join(",");
    assert_eq!(
        spell(RunClass::ALL.iter().map(|v| v.as_str()).collect()),
        "interactive,automation,service,ci,dev,internal"
    );
    assert_eq!(
        spell(Stage::ALL.iter().map(|v| v.as_str()).collect()),
        "first_launch,model_ready,first_turn_submitted,first_turn_ok"
    );
    assert_eq!(
        spell(Elapsed::ALL.iter().map(|v| v.as_str()).collect()),
        "lt_5m,5_60m,1_24h,1_7d,gte_7d"
    );
    assert_eq!(
        spell(FailedBefore::ALL.iter().map(|v| v.as_str()).collect()),
        "0,1_2,3_plus"
    );
    assert_eq!(
        spell(Feature::ALL.iter().map(|v| v.as_str()).collect()),
        "agent,fleet,workflow,mcp,skills,code_mode,web_search,memory,automations,plan,review,hooks,plugins"
    );
    assert_eq!(
        spell(FeatureStage::ALL.iter().map(|v| v.as_str()).collect()),
        "first,repeat,returning"
    );
    assert_eq!(
        spell(Prompt::ALL.iter().map(|v| v.as_str()).collect()),
        "did_that_fix_it,was_this_helpful,setup_blocker"
    );
    assert_eq!(
        spell(Answer::ALL.iter().map(|v| v.as_str()).collect()),
        "yes,no,skip,ignored,never_ask"
    );
    assert_eq!(
        spell(Reason::ALL.iter().map(|v| v.as_str()).collect()),
        "setup,slow,wrong_result,permissions,confusing,other"
    );
    for event in LocalEvent::sample_all() {
        let value = serde_json::to_value(&event).expect("serialize");
        assert_eq!(value["event"], event.name());
        let back: LocalEvent = serde_json::from_value(value).expect("round trip");
        assert_eq!(back, event);
    }
}

#[test]
fn out_of_range_events_and_batches_are_refused() {
    for event in LocalEvent::sample_all() {
        assert!(event.is_bounded(), "{}", event.name());
    }
    let activity = |days_ago, gap_days, age_days| LocalEvent::ActivityDay {
        scope: Scope::Home,
        level: Level::Launch,
        run_class: RunClass::Interactive,
        days_ago,
        gap_days,
        age_days,
    };
    assert!(!activity(8, None, 0).is_bounded());
    assert!(!activity(0, Some(0), 3).is_bounded());
    assert!(!activity(0, Some(32), 31).is_bounded());
    assert!(!activity(0, None, 4).is_bounded());
    assert!(!activity(0, Some(2), 0).is_bounded());
    assert!(!activity(0, Some(2), 32).is_bounded());
    assert!(
        !LocalEvent::Activation {
            stage: Stage::FirstLaunch,
            run_class: RunClass::Ci,
            days_ago: 0,
            elapsed: Elapsed::Lt5m,
            failed_before: FailedBefore::OneOrTwo,
        }
        .is_bounded()
    );
    assert!(
        !LocalEvent::Activation {
            stage: Stage::FirstLaunch,
            run_class: RunClass::Ci,
            days_ago: 0,
            elapsed: Elapsed::OneTo24h,
            failed_before: FailedBefore::Zero,
        }
        .is_bounded()
    );
    assert!(
        !LocalEvent::FeatureDay {
            run_class: RunClass::Dev,
            days_ago: 0,
            features: Default::default(),
        }
        .is_bounded()
    );
    for (provider, model) in [
        ("deepseek", "my-private-finetune"),
        ("acme-internal-gateway", "other"),
        ("deepseek", "/Users/someone/models/local.gguf"),
    ] {
        assert!(
            !LocalEvent::ModelOutcome {
                provider: provider.to_string(),
                model: model.to_string(),
                counters: ModelOutcomeCounters::default(),
            }
            .is_bounded(),
            "{provider}/{model}"
        );
    }
    for (opens, selections) in [(0, 0), (201, 1), (2, 3)] {
        assert!(
            !LocalEvent::ProviderPickerUsage {
                counters: PickerCounters { opens, selections },
            }
            .is_bounded()
        );
    }
    assert!(
        !LocalEvent::FeedbackResponse {
            prompt: Prompt::DidThatFixIt,
            answer: Answer::Yes,
            reason: Some(Reason::Slow),
        }
        .is_bounded()
    );

    for accepted in ["0.10.6", "99.999.999", "1.0.0-rc.1", "0.0.0"] {
        assert!(is_local_app_version(accepted), "{accepted}");
    }
    for refused in [
        "100.0.0",
        "1.1000.0",
        "1.0.1000",
        "01.2.3",
        "1.02.3",
        "1.2",
        "1.2.3.4",
        "v1.2.3",
        "1.2.3-",
        "1.2.3+build",
        "",
    ] {
        assert!(!is_local_app_version(refused), "{refused}");
    }
    assert!(
        !LocalBatch::new(
            Surface::Tui,
            "100.0.0".to_string(),
            vec![activity(0, None, 0)]
        )
        .is_bounded()
    );

    let batch = |surface, events| LocalBatch::new(surface, VERSION.to_string(), events);
    assert!(!batch(Surface::Tui, Vec::new()).is_bounded());
    let distinct: Vec<LocalEvent> = (0..8u8)
        .flat_map(|days_ago| {
            RunClass::ALL
                .iter()
                .map(move |run_class| LocalEvent::ActivityDay {
                    scope: Scope::Home,
                    level: Level::Launch,
                    run_class: *run_class,
                    days_ago,
                    gap_days: None,
                    age_days: 0,
                })
        })
        .collect();
    assert!(!batch(Surface::Tui, distinct[..33].to_vec()).is_bounded());
    assert!(batch(Surface::Tui, distinct[..32].to_vec()).is_bounded());
    assert!(
        !batch(Surface::Tui, vec![activity(0, None, 0); 2]).is_bounded(),
        "one batch never carries the same activity fact twice"
    );
    assert!(
        batch(
            Surface::Tui,
            vec![activity(0, None, 0), activity(1, None, 0)]
        )
        .is_bounded()
    );
    let stage = |stage| LocalEvent::Activation {
        stage,
        run_class: RunClass::Interactive,
        days_ago: 0,
        elapsed: Elapsed::Lt5m,
        failed_before: FailedBefore::Zero,
    };
    assert!(!batch(Surface::Tui, vec![stage(Stage::FirstLaunch); 2]).is_bounded());
    assert!(
        batch(
            Surface::Tui,
            vec![stage(Stage::FirstLaunch), stage(Stage::FirstTurnOk)]
        )
        .is_bounded()
    );
    let features = |days_ago| LocalEvent::FeatureDay {
        run_class: RunClass::Interactive,
        days_ago,
        features: [(Feature::Agent, FeatureStage::First)].into(),
    };
    assert!(!batch(Surface::Tui, vec![features(0), features(0)]).is_bounded());
    assert!(batch(Surface::Tui, vec![features(0), features(1)]).is_bounded());
    assert!(
        !activity(0, Some(5), 3).is_bounded(),
        "a gap never exceeds the age"
    );
    assert!(activity(0, Some(3), 3).is_bounded());
    let over = OutcomeCounters {
        tool_calls: LOCAL_COUNTER_MAX + 1,
        ..OutcomeCounters::default()
    };
    assert!(
        !LocalEvent::OutcomeUsage {
            run_class: RunClass::Ci,
            counters: over
        }
        .is_bounded()
    );
    assert!(
        LocalEvent::OutcomeUsage {
            run_class: RunClass::Ci,
            counters: over.capped()
        }
        .is_bounded()
    );
    assert_eq!(over.capped().tool_calls, 1_000_000);
    assert!(
        !LocalEvent::ClientHealth {
            counters: HealthCounters {
                events_dropped: u32::MAX,
                ..HealthCounters::default()
            }
        }
        .is_bounded()
    );
    assert!(!batch(Surface::Cli, vec![activity(0, None, 0)]).is_bounded());
    assert!(!batch(Surface::AppServer, vec![activity(0, None, 0)]).is_bounded());
    let picker = LocalEvent::ProviderPickerUsage {
        counters: PickerCounters {
            opens: 1,
            selections: 0,
        },
    };
    assert!(batch(Surface::Tui, vec![picker.clone()]).is_bounded());
    assert!(!batch(Surface::Exec, vec![picker.clone()]).is_bounded());
    assert!(!batch(Surface::Tui, vec![picker.clone(), picker]).is_bounded());
    let models: Vec<LocalEvent> = codewhale_config::provider::all_providers()
        .iter()
        .map(|provider| LocalEvent::ModelOutcome {
            provider: provider.id().to_string(),
            model: "other".to_string(),
            counters: ModelOutcomeCounters::default(),
        })
        .take(17)
        .collect();
    assert_eq!(models.len(), 17);
    assert!(batch(Surface::Tui, models[..16].to_vec()).is_bounded());
    assert!(!batch(Surface::Tui, models.clone()).is_bounded());
    assert!(
        !batch(Surface::Tui, vec![models[0].clone(), models[0].clone()]).is_bounded(),
        "one batch never carries two rows for one provider and model"
    );
    let feedback = LocalEvent::FeedbackResponse {
        prompt: Prompt::DidThatFixIt,
        answer: Answer::Skip,
        reason: None,
    };
    assert!(!batch(Surface::Tui, vec![feedback; 5]).is_bounded());

    for hostile in [
        r#"{"event":"activity_day","scope":"home","level":"launch","run_class":"interactive","days_ago":0,"gap_days":null,"age_days":0,"path":"/etc/passwd"}"#,
        r#"{"event":"activity_day","scope":"home","level":"launch","run_class":"owner","days_ago":0,"gap_days":null,"age_days":0}"#,
        r#"{"event":"feature_day","run_class":"dev","days_ago":0,"features":{"my_tool":"first"}}"#,
        r#"{"event":"feedback_response","prompt":"did_that_fix_it","answer":"no","reason":"it deleted my repo"}"#,
        r#"{"event":"shell_usage","counters":{}}"#,
    ] {
        assert!(
            serde_json::from_str::<LocalEvent>(hostile).is_err(),
            "{hostile}"
        );
    }
}

#[test]
fn run_class_takes_the_first_matching_rule() {
    use super::run_class::{RunFacts, classify, env_flag_is_set, is_internal_cohort};
    let base = RunFacts {
        internal: false,
        ci: false,
        release_build: true,
        surface: Surface::Tui,
        tty: true,
        source: SessionSource::Interactive,
    };
    assert_eq!(classify(base), RunClass::Interactive);
    assert_eq!(
        classify(RunFacts {
            internal: true,
            ci: true,
            release_build: false,
            ..base
        }),
        RunClass::Internal
    );
    assert_eq!(
        classify(RunFacts {
            ci: true,
            release_build: false,
            ..base
        }),
        RunClass::Ci
    );
    assert_eq!(
        classify(RunFacts {
            release_build: false,
            ..base
        }),
        RunClass::Dev
    );
    for source in [SessionSource::Resume, SessionSource::Fork] {
        assert_eq!(classify(RunFacts { source, ..base }), RunClass::Interactive);
    }
    assert_eq!(
        classify(RunFacts { tty: false, ..base }),
        RunClass::Automation
    );
    assert_eq!(
        classify(RunFacts {
            source: SessionSource::Unknown,
            ..base
        }),
        RunClass::Automation
    );
    for surface in [Surface::Desktop, Surface::VscodeExtension, Surface::WebApp] {
        assert_eq!(
            classify(RunFacts {
                surface,
                tty: false,
                source: SessionSource::Api,
                ..base
            }),
            RunClass::Interactive
        );
    }
    for surface in [Surface::Serve, Surface::McpServer] {
        assert_eq!(
            classify(RunFacts {
                surface,
                tty: false,
                source: SessionSource::Api,
                ..base
            }),
            RunClass::Service
        );
    }
    assert_eq!(
        classify(RunFacts {
            surface: Surface::Exec,
            source: SessionSource::Unknown,
            ..base
        }),
        RunClass::Automation
    );

    for (value, set) in [
        (None, false),
        (Some(""), false),
        (Some("0"), false),
        (Some("false"), false),
        (Some("true"), true),
        (Some("1"), true),
        (Some("https://ci.example/"), true),
    ] {
        assert_eq!(env_flag_is_set(value), set, "{value:?}");
    }
    assert!(is_internal_cohort(Some("internal")));
    assert!(is_internal_cohort(Some(" internal\n")));
    for other in [None, Some(""), Some("Internal"), Some("staff"), Some("1")] {
        assert!(!is_internal_cohort(other), "{other:?}");
    }
    assert_eq!(
        super::run_class::CI_ENV,
        [
            "CI",
            "GITHUB_ACTIONS",
            "GITLAB_CI",
            "BUILDKITE",
            "CIRCLECI",
            "JENKINS_URL",
            "TF_BUILD",
            "TEAMCITY_VERSION"
        ]
    );
}

#[test]
fn the_cohort_is_read_from_the_user_config_file_it_is_given() {
    let home = tempfile::tempdir().expect("home");
    let config = home.path().join("config.toml");
    std::fs::write(&config, "telemetry_cohort = \"internal\"\n").expect("write config");
    assert_eq!(
        super::run_class::detect(Surface::Exec, SessionSource::Unknown, Some(&config)),
        RunClass::Internal
    );
    let mut parsed = codewhale_config::ConfigToml::default();
    parsed
        .set_value("telemetry_cohort", "internal")
        .expect("set cohort");
    assert_eq!(
        parsed.get_value("telemetry_cohort").as_deref(),
        Some("internal")
    );
    parsed.unset_value("telemetry_cohort").expect("unset");
    assert_eq!(parsed.get_value("telemetry_cohort"), None);
}

fn report(outcome: TurnOutcome, class: Option<FailureClass>) -> TurnReport<'static> {
    TurnReport {
        outcome,
        auto_retries: 0,
        failure_class: class,
        first_output: Some(Duration::from_millis(1500)),
        wall: Duration::from_secs(12),
        provider: codewhale_config::ProviderKind::Deepseek,
        model: "an-unlisted-private-model",
    }
}

fn outcome_of(session: &Session) -> OutcomeCounters {
    match session
        .events(RunClass::Interactive, true)
        .into_iter()
        .next()
        .expect("outcome first")
    {
        LocalEvent::OutcomeUsage { counters, .. } => counters,
        other => panic!("{other:?}"),
    }
}

#[test]
fn recovery_is_classified_from_the_turn_sequence() {
    let start = Instant::now();
    let at = |secs: u64| start + Duration::from_secs(secs);
    let mut session = Session::new(start);

    session.turn_submitted(at(1));
    session.turn_finished(
        &report(TurnOutcome::Failed, Some(FailureClass::Provider)),
        at(2),
    );
    session.turn_submitted(at(60));
    session.turn_finished(&report(TurnOutcome::Ok, None), at(70));

    session.turn_submitted(at(100));
    session.turn_finished(
        &report(TurnOutcome::Failed, Some(FailureClass::Network)),
        at(101),
    );
    session.turn_submitted(at(110));
    session.turn_finished(
        &report(TurnOutcome::Failed, Some(FailureClass::Auth)),
        at(111),
    );
    session.turn_submitted(at(111 + 601));
    session.turn_finished(&report(TurnOutcome::Interrupted, None), at(800));

    session.turn_submitted(at(900));
    session.turn_finished(&report(TurnOutcome::Failed, None), at(901));

    let counters = outcome_of(&session);
    assert_eq!(counters.sessions, 1);
    assert_eq!(counters.sessions_with_turn, 1);
    assert_eq!(counters.turns_submitted, 6);
    assert_eq!(counters.turns_ok, 1);
    assert_eq!(counters.turns_failed, 4);
    assert_eq!(counters.turns_interrupted, 1);
    assert_eq!(counters.recovered_provider, 1);
    assert_eq!(counters.repeat_failure_network, 1);
    assert_eq!(
        counters.unresolved_auth, 1,
        "the next turn started after the ten-minute window"
    );
    assert_eq!(
        counters.unresolved_other, 1,
        "the session ended on a failure nobody retried"
    );
    assert_eq!(counters.sessions_ended_on_failure, 1);
    assert_eq!(counters.first_response_30_120s, 1);
    assert_eq!(counters.first_response_none, 0);
    assert_eq!(counters.ttft_1_3s, 6);
    let recovery_total: u32 = [
        counters.recovered_provider,
        counters.repeat_failure_provider,
        counters.unresolved_provider,
        counters.recovered_network,
        counters.repeat_failure_network,
        counters.unresolved_network,
        counters.recovered_auth,
        counters.repeat_failure_auth,
        counters.unresolved_auth,
        counters.recovered_other,
        counters.repeat_failure_other,
        counters.unresolved_other,
    ]
    .iter()
    .sum();
    assert_eq!(
        recovery_total, counters.turns_failed,
        "every failed turn is resolved exactly once"
    );

    let empty = outcome_of(&Session::new(start));
    assert_eq!(empty.sessions, 1);
    assert_eq!(empty.sessions_with_turn, 0);
    assert_eq!(empty.first_response_none, 1);
}

#[test]
fn retries_tools_code_mode_and_the_picker_are_summed() {
    let start = Instant::now();
    let mut session = Session::new(start);
    session.code_mode_offered();
    session.turn_submitted(start);
    let mut retried = report(TurnOutcome::Ok, None);
    retried.auto_retries = 2;
    session.tool_finished(1, ToolEnd::Failed, false);
    session.tool_finished(2, ToolEnd::Ok, false);
    session.tool_finished(1, ToolEnd::Ok, false);
    session.tool_finished(1, ToolEnd::Ok, false);
    session.tool_finished(3, ToolEnd::Cancelled, false);
    session.tool_finished(4, ToolEnd::Failed, true);
    session.turn_finished(&retried, start);
    session.turn_submitted(start);
    session.tool_finished(4, ToolEnd::Ok, true);
    session.turn_finished(&report(TurnOutcome::Ok, None), start);
    for selected in [true, false, true] {
        session.picker_closed(selected);
    }

    let events = session.events(RunClass::Automation, true);
    let counters = outcome_of(&session);
    assert_eq!(counters.auto_retries, 2);
    assert_eq!(counters.turns_ok_after_retry, 1);
    assert_eq!(counters.tool_calls, 7);
    assert_eq!(counters.tool_errors, 2);
    assert_eq!(
        counters.tool_errors_recovered, 1,
        "a recovery is a later success of the same tool in the same turn"
    );
    assert_eq!(counters.tool_cancelled, 1);
    assert_eq!(
        (
            counters.code_mode_offered,
            counters.code_mode_used,
            counters.code_mode_succeeded
        ),
        (1, 1, 1)
    );
    let LocalEvent::ModelOutcome {
        provider,
        model,
        counters: model_counters,
    } = &events[1]
    else {
        panic!("{:?}", events[1]);
    };
    assert_eq!(provider, "deepseek");
    assert_eq!(model, "other", "an unlisted model name never leaves");
    assert_eq!(model_counters.turns_ok, 2);
    assert_eq!(model_counters.auto_retries, 2);
    assert_eq!(model_counters.ttft_1_3s, 2);
    assert_eq!(model_counters.wall_5_30s, 2);
    assert_eq!(
        events[2],
        LocalEvent::ProviderPickerUsage {
            counters: PickerCounters {
                opens: 3,
                selections: 2
            }
        }
    );
    assert_eq!(
        session.events(RunClass::Automation, false).len(),
        2,
        "a surface without a picker sends no picker counts"
    );
    assert!(events.iter().all(LocalEvent::is_bounded));
}

#[test]
fn model_rows_never_exceed_sixteen() {
    let start = Instant::now();
    let mut session = Session::new(start);
    let catalog = codewhale_config::catalog::bundled_models_dev_catalog();
    let listed: Vec<String> = catalog
        .models
        .keys()
        .chain(
            catalog
                .providers
                .values()
                .flat_map(|entry| entry.models.keys()),
        )
        .map(|id| id.to_ascii_lowercase())
        .filter(|id| crate::event::is_reported_model_id(id))
        .collect::<BTreeSet<String>>()
        .into_iter()
        .take(40)
        .collect();
    assert!(listed.len() > 20, "the bundled catalog lists enough models");
    for (index, model) in listed.iter().enumerate() {
        let provider = if index % 2 == 0 {
            codewhale_config::ProviderKind::Deepseek
        } else {
            codewhale_config::ProviderKind::Custom
        };
        session.turn_submitted(start);
        session.turn_finished(
            &TurnReport {
                provider,
                model: model.as_str(),
                ..report(TurnOutcome::Ok, None)
            },
            start,
        );
    }
    let events = session.events(RunClass::Interactive, true);
    let rows: Vec<(&str, &str, u32)> = events
        .iter()
        .filter_map(|event| match event {
            LocalEvent::ModelOutcome {
                provider,
                model,
                counters,
            } => Some((provider.as_str(), model.as_str(), counters.turns_ok)),
            _ => None,
        })
        .collect();
    assert_eq!(rows.len(), 16);
    assert_eq!(
        rows.iter().map(|row| row.2).sum::<u32>(),
        u32::try_from(listed.len()).expect("count"),
        "no turn is lost when later pairs fold into `other`"
    );
    for provider in ["deepseek", "custom"] {
        assert_eq!(
            rows.iter()
                .filter(|row| row.0 == provider && row.1 == "other")
                .count(),
            1,
            "{provider} folds into one `other` row"
        );
    }
    assert!(events.iter().all(LocalEvent::is_bounded));
}

#[test]
fn tool_names_map_to_a_closed_feature_set() {
    assert_eq!(
        feature_for_tool("execute_tools", false),
        Some(Feature::CodeMode)
    );
    assert_eq!(
        feature_for_tool("code_execution", false),
        Some(Feature::CodeMode)
    );
    assert_eq!(
        feature_for_tool("web_search", false),
        Some(Feature::WebSearch)
    );
    assert_eq!(feature_for_tool("load_skill", false), None);
    assert_eq!(feature_for_tool("todo_write", false), Some(Feature::Plan));
    assert_eq!(feature_for_tool("read_file", false), None);
    assert_eq!(
        feature_for_tool("acme_private_server__delete_everything", true),
        Some(Feature::Mcp)
    );
    assert_eq!(feature_for_tool("execute_tools", true), Some(Feature::Mcp));
    assert_eq!(feature_for_tool("workflow", false), None);
}

fn telemetry_root(home: &tempfile::TempDir) -> PathBuf {
    let root = home.path().join(crate::TELEMETRY_DIR);
    buffer::ensure_dir(&root).expect("root");
    root
}

fn start(root: &Path, surface: Surface, run_class: RunClass) -> Arc<Local> {
    let local = Local::start(
        root.to_path_buf(),
        surface,
        run_class,
        false,
        Instant::now(),
    );
    assert!(local.drain(Wait::Bounded).is_some());
    local
}

fn dry_run(root: &Path) -> impl FnOnce(String, &str) -> Option<SendOutcome> + '_ {
    move |_, receipt| send::write_dry_run(root, receipt)
}

fn dryrun_bodies(root: &Path) -> Vec<Value> {
    buffer::read_lines(&buffer::dryrun_path(root))
        .iter()
        .map(|line| serde_json::from_str(line).expect("a dry-run body"))
        .collect()
}

fn ledger_at(root: &Path) -> Ledger {
    match store::read(root) {
        Stored::Ledger(ledger) => *ledger,
        Stored::Missing => panic!("no ledger"),
        Stored::Unreadable => panic!("unreadable ledger"),
    }
}

fn event_names(body: &Value) -> Vec<&str> {
    body["events"]
        .as_array()
        .expect("events")
        .iter()
        .map(|event| event["event"].as_str().expect("name"))
        .collect()
}

#[test]
fn a_session_marks_the_ledger_and_sends_facts_once_with_its_sums() {
    let home = tempfile::tempdir().expect("home");
    let root = telemetry_root(&home);
    let local = start(&root, Surface::Tui, RunClass::Interactive);

    let ledger = ledger_at(&root);
    assert!(!ledger.preexisting);
    assert_eq!(
        ledger.pending.len(),
        3,
        "home launch, tui launch, first launch"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(store::ledger_path(&root))
            .expect("ledger metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    local.turn_submitted();
    local.turn_finished(&report(TurnOutcome::Failed, Some(FailureClass::Network)));
    local.turn_submitted();
    local.turn_finished(&report(TurnOutcome::Ok, None));
    local.tool_finished("some_private_mcp_tool", true, ToolEnd::Ok);
    local.feature_used(Feature::Agent);
    local.feature_used(Feature::Agent);
    local.with_session(|session| session.picker_closed(true));
    local.feedback(Prompt::DidThatFixIt, Answer::No, Some(Reason::Slow));

    let outcome = send::flush_with(&local, VERSION, Kind::Exit, || true, dry_run(&root));
    assert_eq!(outcome, Some(SendOutcome::DryRun));

    let bodies = dryrun_bodies(&root);
    assert_eq!(bodies.len(), 1);
    let body = &bodies[0];
    assert_eq!(body["schema_version"], 7);
    assert_eq!(body["surface"], "tui");
    let parsed: LocalBatch = serde_json::from_value(body.clone()).expect("a schema 7 batch");
    assert!(parsed.is_bounded());
    let names = event_names(body);
    let count = |name: &str| names.iter().filter(|seen| **seen == name).count();
    assert_eq!(count("activity_day"), 4, "launch and engaged, home and tui");
    assert_eq!(count("activation"), 3);
    assert_eq!(count("feature_day"), 1);
    assert_eq!(count("feedback_response"), 1);
    assert_eq!(count("outcome_usage"), 1);
    assert_eq!(count("model_outcome"), 1);
    assert_eq!(count("provider_picker_usage"), 1);
    assert_eq!(
        count("client_health"),
        0,
        "nothing to report on a first flush"
    );
    let events = body["events"].as_array().expect("events");
    let first_ok = events
        .iter()
        .find(|event| event["stage"] == "first_turn_ok")
        .expect("first_turn_ok");
    assert_eq!(first_ok["failed_before"], "1_2");
    assert_eq!(first_ok["elapsed"], "lt_5m");
    let features = events
        .iter()
        .find(|event| event["event"] == "feature_day")
        .expect("feature_day");
    assert_eq!(
        features["features"],
        serde_json::json!({ "agent": "first", "mcp": "first" })
    );

    let ledger = ledger_at(&root);
    assert!(ledger.pending.is_empty(), "delivered facts are removed");
    assert_eq!(ledger.health.flush_ok, 1);

    assert_eq!(
        send::flush_with(&local, VERSION, Kind::Exit, || true, dry_run(&root)),
        None,
        "sums are sent once, day facts are not repeated, and health is never sent alone"
    );
    assert_eq!(dryrun_bodies(&root).len(), 1);
    assert_eq!(ledger_at(&root).health.flush_ok, 1);

    let later = start(&root, Surface::Tui, RunClass::Interactive);
    later.turn_submitted();
    send::flush_with(&later, VERSION, Kind::Exit, || true, dry_run(&root));
    let bodies = dryrun_bodies(&root);
    let names = event_names(&bodies[1]);
    assert!(
        !names.contains(&"activity_day") && !names.contains(&"activation"),
        "a second session on the same day reports no day fact again: {names:?}"
    );
    assert!(names.contains(&"outcome_usage"));
    assert_eq!(
        bodies[1]["events"]
            .as_array()
            .expect("events")
            .last()
            .expect("health")["counters"]["flush_ok"],
        1,
        "the earlier delivery is reported with the next batch"
    );
    assert_eq!(ledger_at(&root).health.flush_ok, 1);
}

#[test]
fn a_failed_send_keeps_day_facts_and_drops_the_sums() {
    let home = tempfile::tempdir().expect("home");
    let root = telemetry_root(&home);
    let local = start(&root, Surface::Exec, RunClass::Automation);
    local.turn_submitted();
    local.turn_finished(&report(TurnOutcome::Ok, None));

    let mut seen = Vec::new();
    let outcome = send::flush_with(
        &local,
        VERSION,
        Kind::Exit,
        || true,
        |body, _| {
            seen.push(body);
            Some(SendOutcome::Dropped)
        },
    );
    assert_eq!(outcome, Some(SendOutcome::Dropped));
    let ledger = ledger_at(&root);
    assert_eq!(ledger.pending.len(), 7);
    assert!(ledger.pending.iter().all(|fact| fact.in_flight.is_none()));
    assert_eq!(ledger.health.flush_failed, 1);
    assert_eq!(ledger.health.flush_ok, 0);

    let outcome = send::flush_with(
        &local,
        VERSION,
        Kind::Exit,
        || true,
        |body, _| {
            seen.push(body);
            Some(SendOutcome::Accepted)
        },
    );
    assert_eq!(outcome, Some(SendOutcome::Accepted));
    let first: Value = serde_json::from_str(&seen[0]).expect("first body");
    let second: Value = serde_json::from_str(&seen[1]).expect("second body");
    assert!(event_names(&first).contains(&"outcome_usage"));
    let names = event_names(&second);
    assert!(
        !names.contains(&"outcome_usage") && !names.contains(&"model_outcome"),
        "sums are never retried: {names:?}"
    );
    assert_eq!(
        names.iter().filter(|name| **name == "activity_day").count(),
        4
    );
    assert_eq!(
        second["events"]
            .as_array()
            .expect("events")
            .last()
            .expect("health")["counters"]["flush_failed"],
        1
    );
    assert_ne!(
        first["install_id"], second["install_id"],
        "a retry is not linkable to the request it retries"
    );
    let ledger = ledger_at(&root);
    assert!(ledger.pending.is_empty());
    assert_eq!((ledger.health.flush_ok, ledger.health.flush_failed), (1, 0));
}

#[test]
fn a_surface_sends_only_home_facts_and_its_own() {
    let home = tempfile::tempdir().expect("home");
    let root = telemetry_root(&home);
    let terminal = start(&root, Surface::Tui, RunClass::Interactive);
    terminal.turn_submitted();
    terminal.feature_used(Feature::Fleet);
    assert!(terminal.drain(Wait::Bounded).is_some());
    let desktop = start(&root, Surface::Desktop, RunClass::Interactive);
    desktop.turn_submitted();

    send::flush_with(&desktop, VERSION, Kind::Recovery, || true, dry_run(&root));
    let bodies = dryrun_bodies(&root);
    let body = &bodies[0];
    assert_eq!(body["surface"], "desktop");
    let events = body["events"].as_array().expect("events");
    assert_eq!(
        events
            .iter()
            .filter(|event| event["scope"] == "home")
            .count(),
        2,
        "home launch and home engaged go with whichever surface flushes first"
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| event["scope"] == "surface")
            .count(),
        2,
        "only Desktop's own surface tracks"
    );
    assert!(
        events.iter().all(|event| event["event"] != "feature_day"
            && event["event"] != "activation"
            && event["event"] != "outcome_usage"),
        "the terminal's facts and this recovery's sums stay behind: {events:?}"
    );
    let ledger = ledger_at(&root);
    assert!(
        ledger
            .pending
            .iter()
            .all(|fact| fact.surface == Some(Surface::Tui)),
        "what is left belongs to the terminal"
    );
    assert!(!ledger.pending.is_empty());
}

#[test]
fn an_engine_launched_by_an_application_leaves_window_facts_to_the_application() {
    for surface in [Surface::Desktop, Surface::WebApp, Surface::VscodeExtension] {
        let home = tempfile::tempdir().expect("home");
        let root = telemetry_root(&home);
        let engine = start(&root, surface, RunClass::Interactive);
        engine.turn_submitted();
        engine.turn_finished(&report(TurnOutcome::Failed, Some(FailureClass::Provider)));
        engine.turn_submitted();
        engine.turn_finished(&report(TurnOutcome::Ok, None));
        engine.feature_used(Feature::Fleet);
        engine.with_session(|session| session.picker_closed(true));
        engine.feedback(Prompt::DidThatFixIt, Answer::Yes, None);
        assert!(!engine.prompt_due(Prompt::DidThatFixIt));
        assert!(engine.drain(Wait::Bounded).is_some());

        let ledger = ledger_at(&root);
        assert!(
            ledger.activation.is_empty(),
            "{surface:?}: no first-use milestone is recorded by the Engine"
        );
        assert!(ledger.prompts.is_empty());

        store::update(&root, Wait::Bounded, false, |ledger| {
            ledger.mark_stage(
                surface,
                RunClass::Interactive,
                Stage::FirstLaunch,
                1_800_000_000,
                Day::today(),
            );
            ledger.add_feedback(
                surface,
                Prompt::WasThisHelpful,
                Answer::Yes,
                None,
                Day::today(),
            );
        })
        .expect("the application window records its own facts");

        send::flush_with(&engine, VERSION, Kind::Exit, || true, dry_run(&root));
        let bodies = dryrun_bodies(&root);
        assert_eq!(bodies.len(), 1);
        assert_eq!(bodies[0]["surface"], surface.as_str());
        let names = event_names(&bodies[0]);
        for forbidden in ["activation", "feedback_response", "provider_picker_usage"] {
            assert!(
                !names.contains(&forbidden),
                "{surface:?}: the Engine sent `{forbidden}`: {names:?}"
            );
        }
        let count = |name: &str| names.iter().filter(|seen| **seen == name).count();
        assert_eq!(count("activity_day"), 4);
        assert_eq!(count("feature_day"), 1);
        assert_eq!(count("outcome_usage"), 1);
        assert_eq!(count("model_outcome"), 1);
        let left = ledger_at(&root).pending;
        assert_eq!(
            left.len(),
            2,
            "the window's own milestone and answer wait for the window to send them"
        );
        assert!(left.iter().all(|fact| fact.in_flight.is_none()));
    }

    let home = tempfile::tempdir().expect("home");
    let root = telemetry_root(&home);
    let scripted = start(&root, Surface::Exec, RunClass::Automation);
    scripted.with_session(|session| session.picker_closed(true));
    scripted.feedback(Prompt::DidThatFixIt, Answer::Yes, None);
    send::flush_with(&scripted, VERSION, Kind::Exit, || true, dry_run(&root));
    let bodies = dryrun_bodies(&root);
    let names = event_names(&bodies[0]);
    assert!(
        names.contains(&"activation"),
        "an Engine on its own surface reports its own milestones: {names:?}"
    );
    assert!(
        !names.contains(&"feedback_response") && !names.contains(&"provider_picker_usage"),
        "only an interactive run reports what a person did: {names:?}"
    );
}

#[test]
fn two_processes_never_send_the_same_fact() {
    let mut ledger = Ledger::new(false);
    let today = day("2026-12-20");
    ledger.mark_active(Surface::Tui, Level::Engaged, RunClass::Interactive, today);
    let now = 1_800_000_000_000u64;
    let first_mark = ledger.fresh_mark(now);
    let first = ledger.take_pending(Surface::Tui, today, now, 32, Some(first_mark), (true, true));
    assert_eq!(first.len(), 2);
    let second_mark = ledger.fresh_mark(now);
    assert_ne!(first_mark, second_mark);
    let second = ledger.take_pending(
        Surface::Tui,
        today,
        now + 5_000,
        32,
        Some(second_mark),
        (true, true),
    );
    assert!(second.is_empty(), "facts in flight are not taken again");
    let stale = ledger.take_pending(
        Surface::Tui,
        today,
        now + IN_FLIGHT_STALE_MS,
        32,
        Some(second_mark),
        (true, true),
    );
    assert_eq!(
        stale.len(),
        2,
        "a mark older than a minute belongs to a process that died"
    );
    ledger.acknowledge_mark(first_mark);
    assert_eq!(
        ledger.pending.len(),
        2,
        "a late acknowledgement cannot remove another flush's facts"
    );
    ledger.acknowledge_mark(second_mark);
    assert!(ledger.pending.is_empty());

    let home = tempfile::tempdir().expect("home");
    let root = telemetry_root(&home);
    let flushers: Vec<Arc<Local>> = (0..4)
        .map(|_| start(&root, Surface::Exec, RunClass::Automation))
        .collect();
    for local in &flushers {
        local.turn_submitted();
        local.feature_used(Feature::Workflow);
        assert!(local.drain(Wait::Bounded).is_some());
    }
    let gate = Arc::new(std::sync::Barrier::new(flushers.len()));
    let handles: Vec<_> = flushers
        .into_iter()
        .map(|local| {
            let gate = Arc::clone(&gate);
            let root = root.clone();
            std::thread::spawn(move || {
                gate.wait();
                for _ in 0..20 {
                    send::flush_with(&local, VERSION, Kind::Recovery, || true, dry_run(&root));
                    if ledger_at(&root).pending.is_empty() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            })
        })
        .collect();
    for handle in handles {
        handle.join().expect("flusher");
    }
    let mut facts = Vec::new();
    for body in dryrun_bodies(&root) {
        for event in body["events"].as_array().expect("events") {
            if event["event"] != "client_health" {
                facts.push(event.to_string());
            }
        }
    }
    facts.sort();
    let distinct: BTreeSet<&String> = facts.iter().collect();
    assert_eq!(
        facts.len(),
        distinct.len(),
        "a fact was sent twice: {facts:?}"
    );
    assert_eq!(
        facts.len(),
        7,
        "four activity facts, two activations and one feature day: {facts:?}"
    );
    assert!(ledger_at(&root).pending.is_empty());
}

#[test]
fn a_clock_that_moves_backwards_reports_nothing_new_and_blocks_nothing() {
    let mut ledger = Ledger::new(false);
    let today = day("2026-12-20");
    assert!(ledger.mark_active(Surface::Tui, Level::Launch, RunClass::Interactive, today));
    assert!(!ledger.mark_active(
        Surface::Tui,
        Level::Launch,
        RunClass::Interactive,
        day("2026-12-18")
    ));
    assert!(ledger.mark_feature(Surface::Tui, RunClass::Interactive, Feature::Plan, today));
    assert!(!ledger.mark_feature(
        Surface::Tui,
        RunClass::Interactive,
        Feature::Plan,
        day("2026-12-01")
    ));
    assert_eq!(ledger.pending.len(), 3);
    let taken = ledger.take_pending(
        Surface::Tui,
        day("2026-12-18"),
        1_000_000,
        32,
        Some(7),
        (true, true),
    );
    assert_eq!(taken.len(), 3);
    for event in &taken {
        let value = serde_json::to_value(event).expect("event");
        assert_eq!(value["days_ago"], 0, "never a negative age: {value}");
    }
    assert_eq!(
        ledger.pending.len(),
        3,
        "nothing expires because of the clock"
    );
    let earlier = ledger.take_pending(
        Surface::Tui,
        today,
        1_000_000 - IN_FLIGHT_STALE_MS,
        32,
        None,
        (true, true),
    );
    assert_eq!(
        earlier.len(),
        3,
        "a mark dated in the future is not a lock that never opens"
    );
}

#[test]
fn facts_that_would_repeat_in_one_batch_wait_for_the_next() {
    let mut ledger = Ledger::new(false);
    ledger.mark_active(
        Surface::Tui,
        Level::Engaged,
        RunClass::Interactive,
        day("2026-12-21"),
    );
    ledger.mark_active(
        Surface::Tui,
        Level::Engaged,
        RunClass::Interactive,
        day("2026-12-22"),
    );
    ledger.mark_feature(
        Surface::Tui,
        RunClass::Interactive,
        Feature::Plan,
        day("2026-12-21"),
    );
    ledger.mark_feature(
        Surface::Tui,
        RunClass::Interactive,
        Feature::Review,
        day("2026-12-22"),
    );
    let before_the_clock_was_fixed = day("2026-12-20");
    let first = ledger.take_pending(
        Surface::Tui,
        before_the_clock_was_fixed,
        0,
        32,
        Some(1),
        (true, true),
    );
    assert_eq!(
        first.len(),
        3,
        "two days that both read as today send one fact per track: {first:?}"
    );
    assert!(LocalBatch::new(Surface::Tui, VERSION.to_string(), first).is_bounded());
    ledger.acknowledge_mark(1);
    assert_eq!(ledger.pending.len(), 3, "the rest wait");
    let second = ledger.take_pending(
        Surface::Tui,
        before_the_clock_was_fixed,
        0,
        32,
        Some(2),
        (true, true),
    );
    assert_eq!(second.len(), 3);
    assert!(LocalBatch::new(Surface::Tui, VERSION.to_string(), second).is_bounded());
    ledger.acknowledge_mark(2);
    assert!(ledger.pending.is_empty());

    let start = Instant::now();
    let mut session = Session::new(start);
    for _ in 0..3 {
        session.turn_submitted(start);
        session.turn_finished(&report(TurnOutcome::Ok, None), start);
    }
    session.with_tool_calls_for_test(LOCAL_COUNTER_MAX + 5);
    let events = session.events(RunClass::Service, false);
    assert!(events.iter().all(LocalEvent::is_bounded));
    assert_eq!(outcome_of(&session).tool_calls, LOCAL_COUNTER_MAX);

    ledger.health.flush_failed = LOCAL_COUNTER_MAX + 7;
    let health = ledger.take_health().expect("health");
    assert_eq!(health.flush_failed, LOCAL_COUNTER_MAX);
    ledger.clear_health(&health);
    assert_eq!(ledger.health.flush_failed, 7, "what was not sent is kept");
}

#[test]
fn opting_out_deletes_the_ledger_and_the_sent_record() {
    let home = tempfile::tempdir().expect("home");
    let root = telemetry_root(&home);
    let local = start(&root, Surface::Tui, RunClass::Interactive);
    local.turn_submitted();
    send::flush_with(&local, VERSION, Kind::Exit, || true, dry_run(&root));
    local.feature_used(Feature::Review);
    assert!(local.drain(Wait::Bounded).is_some());
    assert!(store::ledger_path(&root).exists());
    assert!(super::sent::sent_path(&root).exists());

    buffer::wipe(&root).expect("wipe");

    assert!(!store::ledger_path(&root).exists());
    assert!(!super::sent::sent_path(&root).exists());
    assert!(super::inspect::pending_facts(&root).is_empty());
    assert!(super::sent::sent_records(&root).is_empty());

    local.turn_submitted();
    local.feature_used(Feature::Hooks);
    local.feedback(Prompt::DidThatFixIt, Answer::Yes, None);
    assert_eq!(local.drain(Wait::Bounded), None);
    let before = dryrun_bodies(&root).len();
    assert_eq!(
        send::flush_with(
            &local,
            VERSION,
            Kind::Exit,
            || !buffer::tombstone_present(&root),
            dry_run(&root)
        ),
        None
    );
    assert_eq!(dryrun_bodies(&root).len(), before);
    assert!(
        !store::ledger_path(&root).exists(),
        "a session that outlives the opt-out cannot recreate the ledger"
    );
    assert!(!super::sent::sent_path(&root).exists());
}

#[test]
fn a_kill_switch_leaves_the_ledger_untouched_and_sends_nothing() {
    let home = tempfile::tempdir().expect("home");
    let root = telemetry_root(&home);
    let local = start(&root, Surface::Tui, RunClass::Interactive);
    local.turn_submitted();
    assert!(local.drain(Wait::Bounded).is_some());
    let before = std::fs::read(store::ledger_path(&root)).expect("ledger");

    let mut forced_off = codewhale_config::ConfigToml::default()
        .resolve_runtime_options(&codewhale_config::CliRuntimeOverrides::default());
    forced_off.telemetry = false;
    forced_off.telemetry_explicit_off = false;
    let decision = crate::decide_in_home(
        Some(home.path()),
        &forced_off,
        &codewhale_config::SetupState::default(),
        Surface::Tui,
    );
    assert_eq!(decision.label(), "forced_off");
    assert_eq!(
        std::fs::read(store::ledger_path(&root)).expect("ledger"),
        before,
        "a run-scoped kill switch erases nothing"
    );

    let mut delivered = 0;
    assert_eq!(
        send::flush_with(
            &local,
            VERSION,
            Kind::Exit,
            || false,
            |_, _| {
                delivered += 1;
                Some(SendOutcome::Accepted)
            }
        ),
        None
    );
    assert_eq!(delivered, 0);
    assert_eq!(
        std::fs::read(store::ledger_path(&root)).expect("ledger"),
        before,
        "a flush that is no longer permitted does not touch the ledger"
    );
    assert!(dryrun_bodies(&root).is_empty());
}

#[test]
fn consent_is_checked_again_immediately_before_the_request() {
    let home = tempfile::tempdir().expect("home");
    let root = telemetry_root(&home);
    let local = start(&root, Surface::Tui, RunClass::Interactive);
    let checks = std::cell::Cell::new(0);
    let mut delivered = 0;
    let outcome = send::flush_with(
        &local,
        VERSION,
        Kind::Exit,
        || {
            checks.set(checks.get() + 1);
            checks.get() == 1
        },
        |_, _| {
            delivered += 1;
            Some(SendOutcome::Accepted)
        },
    );
    assert_eq!(outcome, None);
    assert_eq!(checks.get(), 2);
    assert_eq!(delivered, 0);
    let ledger = ledger_at(&root);
    assert_eq!(
        ledger.pending.len(),
        3,
        "the facts wait for a permitted flush"
    );
    assert!(ledger.pending.iter().all(|fact| fact.in_flight.is_none()));
    assert_eq!(ledger.health.flush_failed, 0);
}

#[test]
fn an_unarmed_process_creates_nothing() {
    let home = tempfile::tempdir().expect("home");
    assert!(!crate::is_armed());
    assert!(!super::is_active());
    super::session_started(SessionSource::Interactive);
    super::turn_submitted();
    super::turn_finished(report(TurnOutcome::Ok, None));
    super::tool_finished("execute_tools", false, ToolEnd::Ok);
    super::feature_used(Feature::Agent);
    super::code_mode_offered();
    super::picker_closed(true);
    super::feedback(Prompt::DidThatFixIt, Answer::Yes, None);
    super::feedback_prompt_shown(Prompt::DidThatFixIt);
    crate::session_counters().bump(crate::Counter::FleetDispatch);
    assert!(!super::feedback_prompt_due(Prompt::DidThatFixIt));
    assert!(!super::is_active());
    assert_eq!(super::run_class(), None);
    assert!(
        std::fs::read_dir(home.path())
            .expect("home")
            .next()
            .is_none(),
        "nothing was created"
    );
    let root = home.path().join(crate::TELEMETRY_DIR);
    assert!(super::inspect::pending_facts(&root).is_empty());
    assert!(super::sent::sent_records(&root).is_empty());
    assert!(!root.exists(), "the inspector reads; it never creates");
}

fn string_leaves(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(text) => out.push(text.clone()),
        Value::Array(items) => items.iter().for_each(|item| string_leaves(item, out)),
        Value::Object(map) => {
            for (key, item) in map {
                out.push(key.clone());
                string_leaves(item, out);
            }
        }
        _ => {}
    }
}

#[test]
fn the_body_never_carries_the_install_id_a_path_a_private_model_or_free_text() {
    let home = tempfile::tempdir().expect("home");
    let root = telemetry_root(&home);
    let install = crate::envelope::read_or_create_install_id(&root).expect("install id");
    let private_model = "/Users/someone/models/acme-secret-finetune.gguf";
    let local = start(&root, Surface::Tui, RunClass::Interactive);
    local.turn_submitted();
    local.turn_finished(&TurnReport {
        provider: codewhale_config::ProviderKind::Custom,
        model: private_model,
        ..report(TurnOutcome::Failed, Some(FailureClass::Auth))
    });
    local.tool_finished("acme_private_server__read_payroll", true, ToolEnd::Failed);
    local.tool_finished("execute_tools", false, ToolEnd::Ok);
    local.with_session(|session| session.picker_closed(false));
    local.feedback(Prompt::DidThatFixIt, Answer::No, Some(Reason::WrongResult));
    send::flush_with(&local, VERSION, Kind::Exit, || true, dry_run(&root));

    let raw = buffer::read_lines(&buffer::dryrun_path(&root));
    assert_eq!(raw.len(), 1);
    let body = &raw[0];
    assert!(!body.contains(&install.install_id));
    for forbidden in [
        private_model,
        "acme",
        "payroll",
        "gguf",
        home.path().to_str().expect("utf-8 home"),
        "/Users",
    ] {
        assert!(!body.contains(forbidden), "{forbidden} reached the body");
    }
    assert!(
        !std::fs::read_to_string(store::ledger_path(&root))
            .expect("ledger")
            .contains(&install.install_id)
    );

    let value: Value = serde_json::from_str(body).expect("body");
    let mut closed: BTreeSet<String> = BTreeSet::new();
    let mut add = |values: Vec<&'static str>| closed.extend(values.into_iter().map(String::from));
    add(LocalBatch::FIELDS.to_vec());
    add(OutcomeCounters::FIELDS.to_vec());
    add(ModelOutcomeCounters::FIELDS.to_vec());
    add(PickerCounters::FIELDS.to_vec());
    add(HealthCounters::FIELDS.to_vec());
    add(RunClass::ALL.iter().map(|v| v.as_str()).collect());
    add(Level::ALL.iter().map(|v| v.as_str()).collect());
    add(Scope::ALL.iter().map(|v| v.as_str()).collect());
    add(Stage::ALL.iter().map(|v| v.as_str()).collect());
    add(Elapsed::ALL.iter().map(|v| v.as_str()).collect());
    add(FailedBefore::ALL.iter().map(|v| v.as_str()).collect());
    add(Feature::ALL.iter().map(|v| v.as_str()).collect());
    add(FeatureStage::ALL.iter().map(|v| v.as_str()).collect());
    add(Prompt::ALL.iter().map(|v| v.as_str()).collect());
    add(Answer::ALL.iter().map(|v| v.as_str()).collect());
    add(Reason::ALL.iter().map(|v| v.as_str()).collect());
    add(LOCAL_SURFACES.iter().map(|v| v.as_str()).collect());
    add(Os::ALL.iter().map(|v| v.as_str()).collect());
    add(vec![
        "event",
        "scope",
        "level",
        "run_class",
        "days_ago",
        "gap_days",
        "age_days",
        "stage",
        "elapsed",
        "failed_before",
        "features",
        "counters",
        "provider",
        "model",
        "prompt",
        "answer",
        "reason",
        "activity_day",
        "activation",
        "feature_day",
        "outcome_usage",
        "model_outcome",
        "provider_picker_usage",
        "feedback_response",
        "client_health",
        "other",
        "none",
        "custom",
    ]);
    let mut leaves = Vec::new();
    string_leaves(&value, &mut leaves);
    for leaf in leaves {
        let allowed = closed.contains(&leaf)
            || leaf == VERSION
            || leaf == value["sent_at"].as_str().expect("sent_at")
            || leaf == value["install_id"].as_str().expect("install_id");
        assert!(allowed, "`{leaf}` is not a closed value");
    }
}

#[test]
fn the_sending_path_cannot_read_the_persistent_install_id() {
    for (name, source) in [
        ("send.rs", include_str!("send.rs")),
        ("schema.rs", include_str!("schema.rs")),
        ("ledger.rs", include_str!("ledger.rs")),
        ("session.rs", include_str!("session.rs")),
        ("mod.rs", include_str!("mod.rs")),
    ] {
        for reader in ["read_or_create_install_id", "InstallId", "install_id_path"] {
            assert!(
                !source.contains(reader),
                "{name} names `{reader}`, the persistent install identity"
            );
        }
    }
    let store_source = include_str!("store.rs");
    assert!(!store_source.contains("read_or_create_install_id"));
    assert!(!store_source.contains("InstallId"));
}

#[test]
fn prior_telemetry_state_makes_a_new_ledger_pre_existing() {
    let home = tempfile::tempdir().expect("home");
    let root = telemetry_root(&home);
    assert!(!store::had_prior_state(&root), "an empty home is new");

    let mut state = crate::envelope::TelemetryState {
        last_version: Some("0.10.6".to_string()),
        ledger_aware: true,
        ..Default::default()
    };
    crate::envelope::write_state(&root, &state).expect("state");
    assert!(
        !store::had_prior_state(&root),
        "a version first recorded by a ledger-keeping build is not prior state"
    );
    state.ledger_aware = false;
    crate::envelope::write_state(&root, &state).expect("state");
    assert!(
        store::had_prior_state(&root),
        "a version recorded by an older build is"
    );
    std::fs::remove_file(buffer::state_path(&root)).expect("remove state");

    crate::envelope::read_or_create_install_id(&root).expect("install id");
    assert!(!store::had_prior_state(&root), "an id minted today is new");
    let yesterday = std::time::SystemTime::now() - Duration::from_secs(2 * 86_400);
    std::fs::File::options()
        .write(true)
        .open(buffer::install_id_path(&root))
        .expect("open id")
        .set_modified(yesterday)
        .expect("backdate id");
    assert!(
        store::had_prior_state(&root),
        "an id minted on an earlier day is prior state"
    );

    let local = Local::start(
        root.clone(),
        Surface::Tui,
        RunClass::Interactive,
        store::had_prior_state(&root),
        Instant::now(),
    );
    assert!(local.drain(Wait::Bounded).is_some());
    local.turn_submitted();
    local.turn_finished(&report(TurnOutcome::Ok, None));
    send::flush_with(&local, VERSION, Kind::Exit, || true, dry_run(&root));
    local.feature_used(Feature::Agent);
    send::flush_with(&local, VERSION, Kind::Exit, || true, dry_run(&root));
    let ledger = ledger_at(&root);
    assert!(ledger.preexisting);
    assert_eq!(ledger.created, Some(Day::today()));
    assert!(ledger.tracks.values().all(|track| track.pre));
    let bodies = dryrun_bodies(&root);
    let events: Vec<&Value> = bodies
        .iter()
        .flat_map(|body| body["events"].as_array().expect("events"))
        .collect();
    assert!(events.iter().all(|event| event["event"] != "activation"));
    assert!(
        events
            .iter()
            .any(|event| event["features"]["agent"] == "returning"),
        "a feature's history before the ledger is unknown, so it is not a first use"
    );
    for event in events
        .iter()
        .filter(|event| event["event"] == "activity_day")
    {
        assert_eq!(event["gap_days"], 31);
        assert_eq!(event["age_days"], 31);
    }
}

#[test]
fn an_unreadable_ledger_is_replaced_by_a_pre_existing_one() {
    let home = tempfile::tempdir().expect("home");
    let root = telemetry_root(&home);
    for garbage in [
        "not json".to_string(),
        r#"{"version":2,"preexisting":false,"tracks":{},"features":{},"activation":{},"pending":[],"health":{}}"#.to_string(),
        r#"{"version":1,"preexisting":false,"tracks":{"home|launch|owner":{"first":"2026-12-01","last":"2026-12-01"}},"features":{},"activation":{},"pending":[],"health":{"flush_ok":0,"flush_failed":0,"events_dropped":0,"spools_recovered":0,"spools_expired":0,"reports_expired":0,"restart_loop_suppressed":0}}"#.to_string(),
        " ".repeat(300 * 1024),
    ] {
        std::fs::write(store::ledger_path(&root), garbage).expect("plant");
        assert!(matches!(store::read(&root), Stored::Unreadable));
        let preexisting = store::update(&root, Wait::Bounded, false, |ledger| ledger.preexisting);
        assert_eq!(preexisting, Some(true));
        std::fs::remove_file(store::ledger_path(&root)).ok();
    }

    let planted = r#"{"version":1,"preexisting":false,"tracks":{},"features":{},"activation":{},"pending":[
        {"day":"2026-12-20","surface":"tui","event":{"event":"activity_day","scope":"home","level":"launch","run_class":"interactive","gap_days":null,"age_days":0}},
        {"day":"2026-12-20","surface":null,"event":{"event":"activity_day","scope":"home","level":"launch","run_class":"interactive","gap_days":7,"age_days":0}},
        {"day":"2026-12-20","surface":null,"event":{"event":"activity_day","scope":"home","level":"engaged","run_class":"interactive","gap_days":null,"age_days":0}}
    ],"health":{"flush_ok":0,"flush_failed":0,"events_dropped":0,"spools_recovered":0,"spools_expired":0,"reports_expired":0,"restart_loop_suppressed":0}}"#;
    let mut ledger: Ledger = serde_json::from_str(planted).expect("a well-formed ledger");
    let taken = ledger.take_pending(Surface::Tui, day("2026-12-20"), 0, 32, None, (true, true));
    assert_eq!(
        taken.len(),
        1,
        "facts that break a range or name the wrong owner are dropped, not sent"
    );
    assert_eq!(ledger.pending.len(), 1);
    assert_eq!(ledger.health.events_dropped, 2);
}

#[test]
fn a_restart_looping_service_reports_its_first_failures_then_goes_quiet() {
    let mut ledger = Ledger::new(false);
    let start = 1_800_000_000i64;
    for attempt in 0..SERVICE_FAILURE_THRESHOLD {
        assert!(
            !ledger.note_short_error_exit(start + attempt as i64 * 5),
            "failure {attempt} is still reported"
        );
    }
    assert!(ledger.note_short_error_exit(start + 20));
    assert!(ledger.note_short_error_exit(start + 25));
    assert_eq!(ledger.health.restart_loop_suppressed, 2);
    assert!(
        !ledger.note_short_error_exit(start + 25 + 3600),
        "an hour without a short failure ends the loop"
    );
    assert!(ledger.service_failures.len() <= 8);

    let home = tempfile::tempdir().expect("home");
    let root = telemetry_root(&home);
    let short = Duration::from_secs(5);
    let suppresses = |surface, class, ran_for| {
        super::restart_loop_suppresses(&root, surface, false, class, ran_for)
    };
    assert!(!suppresses(Surface::Tui, ExitClass::Error, short));
    assert!(!suppresses(Surface::Exec, ExitClass::Error, short));
    assert!(!suppresses(Surface::Cli, ExitClass::Error, short));
    assert!(!suppresses(Surface::Serve, ExitClass::Clean, short));
    assert!(!suppresses(Surface::Serve, ExitClass::Signal, short));
    assert!(!suppresses(
        Surface::Serve,
        ExitClass::Error,
        Duration::from_secs(60)
    ));
    assert!(
        !store::ledger_path(&root).exists(),
        "none of those is a short service failure"
    );
    let outcomes: Vec<bool> = (0..5)
        .map(|_| suppresses(Surface::Serve, ExitClass::Error, short))
        .collect();
    assert_eq!(outcomes, [false, false, false, true, true]);
    assert!(suppresses(Surface::McpServer, ExitClass::Error, short));
    assert_eq!(ledger_at(&root).health.restart_loop_suppressed, 3);

    buffer::wipe(&root).expect("wipe");
    assert!(
        !suppresses(Surface::Serve, ExitClass::Error, short),
        "with telemetry off nothing is noted"
    );
    assert!(!store::ledger_path(&root).exists());
}

#[test]
fn the_sent_record_keeps_the_last_twenty_bodies_of_both_families() {
    let home = tempfile::tempdir().expect("home");
    let root = telemetry_root(&home);
    for index in 0..25 {
        let body = format!("{{\"schema_version\":4,\"n\":{index}}}");
        assert_eq!(
            client::send_body_for_config(&root, None, VERSION, body, None),
            SendOutcome::DryRun
        );
    }
    let local = start(&root, Surface::Tui, RunClass::Interactive);
    send::flush_with(&local, VERSION, Kind::Exit, || true, dry_run(&root));

    let records = super::sent::sent_records(&root);
    assert_eq!(records.len(), super::sent::SENT_MAX_RECORDS);
    assert_eq!(records[0].body, "{\"schema_version\":4,\"n\":6}");
    let last = records.last().expect("last");
    assert_eq!(last.mode, super::sent::SentMode::DryRun);
    assert_eq!(
        Some(&last.body),
        buffer::read_lines(&buffer::dryrun_path(&root)).last(),
        "the record is the body, byte for byte"
    );
    assert!(last.body.contains("\"schema_version\":7"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(super::sent::sent_path(&root))
            .expect("sent metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    let accepted = client::send_with_transport(
        &root,
        Some("https://telemetry.example/v1/telemetry"),
        &crate::event::Batch {
            schema_version: crate::SCHEMA_VERSION,
            notice_version: crate::NOTICE_VERSION,
            sent_at: "2026-12-20T00:00:00Z".to_string(),
            install_id: "00000000-0000-4000-8000-000000000000".to_string(),
            app_version: VERSION.to_string(),
            git_sha: None,
            surface: Surface::Exec,
            os: Os::Linux,
            arch: crate::Arch::X86_64,
            libc: crate::Libc::Gnu,
            tty: false,
            events: Vec::new(),
        },
        |_, _, _| SendOutcome::Accepted,
    );
    assert_eq!(accepted, SendOutcome::Accepted);
    let dropped = client::send_with_transport(
        &root,
        Some("https://telemetry.example/v1/telemetry"),
        &crate::event::Batch {
            schema_version: crate::SCHEMA_VERSION,
            notice_version: crate::NOTICE_VERSION,
            sent_at: "2026-12-20T00:00:01Z".to_string(),
            install_id: "00000000-0000-4000-8000-000000000000".to_string(),
            app_version: VERSION.to_string(),
            git_sha: None,
            surface: Surface::Exec,
            os: Os::Linux,
            arch: crate::Arch::X86_64,
            libc: crate::Libc::Gnu,
            tty: false,
            events: Vec::new(),
        },
        |_, _, _| SendOutcome::Dropped,
    );
    assert_eq!(dropped, SendOutcome::Dropped);
    let records = super::sent::sent_records(&root);
    let last = records.last().expect("last");
    assert_eq!(last.mode, super::sent::SentMode::Sent);
    assert!(last.body.contains("2026-12-20T00:00:00Z"));
    assert!(
        records
            .iter()
            .all(|record| !record.body.contains("00:00:01Z")),
        "a body that was not accepted is not recorded as sent"
    );
}

#[test]
fn the_inspector_shows_what_the_next_flush_would_send() {
    let home = tempfile::tempdir().expect("home");
    let root = telemetry_root(&home);
    let terminal = start(&root, Surface::Tui, RunClass::Interactive);
    terminal.turn_submitted();
    terminal.feature_used(Feature::Plan);
    assert!(terminal.drain(Wait::Bounded).is_some());
    let before = std::fs::read(store::ledger_path(&root)).expect("ledger");

    let pending = super::inspect::pending_facts(&root);
    assert_eq!(
        std::fs::read(store::ledger_path(&root)).expect("ledger"),
        before,
        "inspection does not change the ledger"
    );
    assert_eq!(pending.len(), 2);
    assert_eq!(pending[0].sender, None);
    assert_eq!(pending[0].events.len(), 2, "home launch and home engaged");
    assert_eq!(pending[1].sender, Some(Surface::Tui));
    let shown: Vec<Value> = pending
        .iter()
        .flat_map(|group| group.events.iter())
        .map(|event| serde_json::to_value(event).expect("event"))
        .collect();

    send::flush_with(&terminal, VERSION, Kind::Recovery, || true, dry_run(&root));
    let sent = dryrun_bodies(&root);
    let sent: Vec<&Value> = sent[0]["events"]
        .as_array()
        .expect("events")
        .iter()
        .collect();
    assert_eq!(shown.len(), sent.len());
    for event in &shown {
        assert!(sent.contains(&event), "{event} was shown but not sent");
    }
    assert!(super::inspect::pending_facts(&root).is_empty());
}

#[test]
fn an_optional_question_is_due_at_most_once_in_thirty_days_per_home() {
    let home = tempfile::tempdir().expect("home");
    let root = telemetry_root(&home);
    let first = start(&root, Surface::Tui, RunClass::Interactive);
    assert!(first.prompt_due(Prompt::DidThatFixIt));
    first.prompt_shown(Prompt::DidThatFixIt);
    assert!(!first.prompt_due(Prompt::DidThatFixIt));
    assert!(first.drain(Wait::Bounded).is_some());

    let second = start(&root, Surface::Tui, RunClass::Interactive);
    assert!(
        !second.prompt_due(Prompt::DidThatFixIt),
        "another session on the same home knows it was shown"
    );
    assert!(second.prompt_due(Prompt::WasThisHelpful));

    store::update(&root, Wait::Bounded, false, |ledger| {
        ledger
            .prompts
            .insert(Prompt::DidThatFixIt, day("2026-01-01"));
    })
    .expect("backdate");
    let third = start(&root, Surface::Tui, RunClass::Interactive);
    assert!(third.prompt_due(Prompt::DidThatFixIt));
}

#[test]
fn a_pending_interactive_answer_waits_for_an_interactive_sender() {
    let home = tempfile::tempdir().expect("home");
    let root = telemetry_root(&home);
    let terminal = start(&root, Surface::Tui, RunClass::Interactive);
    terminal.feedback(Prompt::DidThatFixIt, Answer::Yes, None);
    terminal.drain(Wait::Bounded).expect("feedback");
    for class in [RunClass::Ci, RunClass::Dev, RunClass::Internal] {
        let other = start(&root, Surface::Tui, class);
        send::flush_with(&other, VERSION, Kind::Exit, || true, dry_run(&root));
    }
    assert!(
        dryrun_bodies(&root)
            .iter()
            .all(|b| !event_names(b).contains(&"feedback_response"))
    );
    send::flush_with(&terminal, VERSION, Kind::Exit, || true, dry_run(&root));
    assert!(
        event_names(dryrun_bodies(&root).last().expect("terminal")).contains(&"feedback_response")
    );
}

#[test]
fn receipts_replace_request_ids_and_preflight_skips_are_not_network_failures() {
    let home = tempfile::tempdir().expect("home");
    let root = telemetry_root(&home);
    let local = start(&root, Surface::Exec, RunClass::Automation);
    assert_eq!(
        send::flush_with(&local, VERSION, Kind::Recovery, || true, |_, _| None),
        None
    );
    let ledger = ledger_at(&root);
    assert_eq!(ledger.health.flush_failed, 0);
    assert!(ledger.pending.iter().all(|f| f.in_flight.is_none()));
    let mut id = String::new();
    send::flush_with(
        &local,
        VERSION,
        Kind::Exit,
        || true,
        |wire, receipt| {
            let mut batch: Value = serde_json::from_str(&wire).expect("batch");
            id = batch["install_id"].as_str().expect("wire uuid").to_string();
            assert!(!receipt.contains(&id));
            batch["install_id"] = Value::from("00000000-0000-4000-8000-000000000000");
            assert_eq!(
                batch,
                serde_json::from_str::<Value>(receipt).expect("receipt")
            );
            Some(SendOutcome::Accepted)
        },
    );
    assert!(!id.is_empty());
    let sent = super::sent::sent_records(&root);
    assert_eq!(sent.len(), 1);
    assert!(!sent[0].body.contains(&id));
    assert!(
        !std::fs::read_to_string(store::ledger_path(&root))
            .expect("ledger")
            .contains(&id)
    );
}

#[test]
fn a_looping_service_defers_recovery_until_a_healthy_exit() {
    let home = tempfile::tempdir().expect("home");
    let root = telemetry_root(&home);
    let _first = start(&root, Surface::Serve, RunClass::Service);
    for _ in 0..SERVICE_FAILURE_THRESHOLD {
        super::restart_loop_suppresses(
            &root,
            Surface::Serve,
            false,
            ExitClass::Error,
            Duration::from_secs(1),
        );
    }
    let next = Local::start(
        root.clone(),
        Surface::Serve,
        RunClass::Service,
        false,
        Instant::now(),
    );
    assert_eq!(next.drain(Wait::Bounded), Some(false));
    assert!(!ledger_at(&root).pending.is_empty());
    send::flush_with(&next, VERSION, Kind::Exit, || true, dry_run(&root));
    assert!(ledger_at(&root).pending.is_empty());
}

#[test]
fn collector_provider_ids_equal_the_runtime_registry() {
    let source = include_str!("../../../../telemetry-ingest/src/catalog.generated.ts");
    let (_, values) = source
        .split_once("PROVIDER_IDS: ReadonlySet<string> = new Set([")
        .expect("provider set");
    let (list, _) = values.split_once("]);").expect("end of provider set");
    let actual: Vec<String> = list
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_str(line.trim_end_matches(',')).expect("quoted provider id"))
        .collect();
    let mut expected: Vec<String> = codewhale_config::provider::all_providers()
        .iter()
        .map(|provider| provider.id().to_ascii_lowercase())
        .collect();
    expected.sort();
    assert!(!expected.is_empty());
    assert_eq!(actual, expected);
}

#[test]
fn rearming_retries_an_incomplete_wipe_before_removing_the_tombstone() {
    let home = tempfile::tempdir().expect("home");
    let root = telemetry_root(&home);
    let ledger = store::ledger_path(&root);
    let receipt = super::sent::sent_path(&root);
    std::fs::create_dir_all(&ledger).unwrap();
    assert!(buffer::wipe(&root).is_err());
    let observed = buffer::tombstone_generation(&root)
        .unwrap()
        .expect("disabled");
    assert!(buffer::arm(&root, Some(&observed), || true).is_err());
    assert!(buffer::tombstone_present(&root));
    std::fs::remove_dir(&ledger).unwrap();
    std::fs::write(&ledger, b"prior pending facts").unwrap();
    std::fs::write(&receipt, b"prior receipts").unwrap();
    buffer::arm(&root, Some(&observed), || true).unwrap();
    assert!(!ledger.exists() && !receipt.exists());
    assert!(!buffer::tombstone_present(&root));
}

#[test]
fn a_partially_reclaimed_reservation_cannot_repeat_home_facts() {
    let home = tempfile::tempdir().expect("home");
    let root = telemetry_root(&home);
    let local = start(&root, Surface::Tui, RunClass::Interactive);
    let first = std::cell::Cell::new(true);
    let outcome = send::flush_with(
        &local,
        VERSION,
        Kind::Exit,
        || {
            if !first.replace(false) {
                store::update(&root, Wait::Bounded, false, |ledger| {
                    let at = ledger.pending[0].in_flight.unwrap() + IN_FLIGHT_STALE_MS + 1;
                    let reclaimed = ledger.take_pending(
                        Surface::Exec,
                        Day::today(),
                        at,
                        32,
                        Some(at),
                        (true, false),
                    );
                    assert_eq!(reclaimed.len(), 1);
                    ledger.acknowledge_mark(at);
                })
                .unwrap();
            }
            true
        },
        |_, _| panic!("a sibling already sent the home fact"),
    );
    assert_eq!(outcome, None);
    let ledger = ledger_at(&root);
    assert_eq!(ledger.pending.len(), 2);
    assert!(
        ledger
            .pending
            .iter()
            .all(|f| f.surface == Some(Surface::Tui) && f.in_flight.is_none())
    );
}
