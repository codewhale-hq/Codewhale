use super::*;
use crate::approval_log::ApprovalDecider;
use crate::llm_client::mock::{MockLlmClient, canned};
use crate::tools::web::consent::{CONSENT_APPROVAL_KEY_PREFIX, DECLINED_MESSAGE};
use codewhale_net::network_policy::{DecisionToml, NetworkPolicy, NetworkPolicyDecider};
use codewhale_runtime::config::{
    PersistedSearchChoice, SearchProvider, SearchThirdParty, read_persisted_search_choice,
};

const SEARCH_CALL: &str = "call-search";
const SEARCH_INPUT: &str = r#"{"action":"search","query":"rust let chains"}"#;

#[derive(Clone, Copy)]
enum Answer {
    Allow,
    Deny,
    AllowBy(ApprovalDecider),
}

struct Scenario<'a> {
    config_toml: &'a str,
    interactive: bool,
    pin_before_answer: Option<SearchProvider>,
    answer: Answer,
}

impl Default for Scenario<'_> {
    fn default() -> Self {
        Self {
            config_toml: "",
            interactive: true,
            pin_before_answer: None,
            answer: Answer::Allow,
        }
    }
}

struct Card {
    input: Value,
    approval_key: String,
    approval_grouping_key: String,
    force_prompt: bool,
}

struct Run {
    cards: Vec<Card>,
    result: Result<ToolResult, ToolError>,
    persisted: PersistedSearchChoice,
}

fn deny_all_network() -> NetworkPolicyDecider {
    NetworkPolicyDecider::new(
        NetworkPolicy {
            default: DecisionToml::Deny,
            audit: false,
            ..NetworkPolicy::default()
        },
        None,
    )
}

async fn run_search(scenario: Scenario<'_>) -> Run {
    let _lock = lock_test_env();
    let dir = tempdir().expect("tempdir");
    let home = dir.path().join("home");
    fs::create_dir_all(&home).expect("home");
    let _codewhale_home = EnvVarGuard::set("CODEWHALE_HOME", &home);
    let _home = EnvVarGuard::set("HOME", &home);
    let _user_profile = EnvVarGuard::set("USERPROFILE", &home);
    let _search_provider = EnvVarGuard::remove("CODEWHALE_SEARCH_PROVIDER");
    let _search_key = EnvVarGuard::remove("CODEWHALE_SEARCH_API_KEY");
    let _tavily = EnvVarGuard::remove("TAVILY_API_KEY");
    let _firecrawl = EnvVarGuard::remove("FIRECRAWL_API_KEY");
    let workspace = dir.path().join("workspace");
    fs::create_dir_all(&workspace).expect("workspace");
    let config_path = dir.path().join("config.toml");
    fs::write(&config_path, scenario.config_toml).expect("config.toml");

    let mut api_config = Config::default();
    api_config.loaded_config_path = Some(config_path.clone());
    let mock = Arc::new(MockLlmClient::new(vec![
        canned::tool_call_turn(SEARCH_CALL, "Web", SEARCH_INPUT),
        canned::simple_text_turn("done"),
    ]));
    let (mut engine, mut handle) = Engine::new_with_model_client(
        EngineConfig {
            workspace: workspace.clone(),
            snapshots_enabled: false,
            subagents_enabled: false,
            memory_enabled: false,
            search_provider: SearchProvider::Firecrawl,
            search_native: Some(false),
            search_third_party: None,
            search_consent_implied: false,
            network_policy: Some(deny_all_network()),
            ..EngineConfig::default()
        },
        &api_config,
        mock,
    );
    if scenario.interactive {
        engine.attach_owner_surface_for_tests(&mut handle);
    }
    let task = tokio::spawn(engine.run());
    handle
        .send(external_user_message_op(
            "Search the web.",
            AppMode::Agent,
            &api_config,
        ))
        .await
        .expect("send turn");

    let mut cards = Vec::new();
    let mut result = None;
    let mut rx = handle.rx_event.write().await;
    loop {
        let event = tokio::time::timeout(model_turn_event_timeout(), rx.recv())
            .await
            .expect("timed out waiting for the turn")
            .expect("engine event stream closed");
        match event {
            Event::ApprovalRequired {
                id,
                input,
                approval_key,
                approval_grouping_key,
                approval_force_prompt,
                ..
            } => {
                cards.push(Card {
                    input,
                    approval_key,
                    approval_grouping_key,
                    force_prompt: approval_force_prompt,
                });
                if let Some(provider) = scenario.pin_before_answer {
                    codewhale_runtime::config_persistence::persist_table_string_key(
                        Some(&config_path),
                        "search",
                        "provider",
                        provider.as_str(),
                    )
                    .expect("pin provider");
                }
                match scenario.answer {
                    Answer::Allow => handle.approve_tool_call(id).await.expect("allow"),
                    Answer::Deny => handle.deny_tool_call(id).await.expect("deny"),
                    Answer::AllowBy(by) => handle
                        .approve_tool_call_by(id, by)
                        .await
                        .expect("automatic allow"),
                }
            }
            Event::ToolCallComplete {
                model_call: Some(model_call),
                result: completed,
                ..
            } if model_call.provider_id == SEARCH_CALL => result = Some(completed),
            Event::TurnComplete { .. } => break,
            _ => {}
        }
    }
    drop(rx);
    handle.send(Op::Shutdown).await.expect("shutdown");
    task.await.expect("engine task");

    Run {
        cards,
        result: result.expect("the search call completes"),
        persisted: read_persisted_search_choice(&config_path).expect("read config.toml"),
    }
}

fn attempted_host(result: &Result<ToolResult, ToolError>) -> String {
    let error = result
        .as_ref()
        .expect_err("a search that reached its backend meets the deny-all network policy");
    let message = error.to_string();
    assert!(message.contains("blocked by network policy"), "{message}");
    message
}

fn declined(result: &Result<ToolResult, ToolError>) {
    let output = result
        .as_ref()
        .expect("a declined search is a short result");
    assert_eq!(output.content, DECLINED_MESSAGE);
}

#[tokio::test]
async fn unset_consent_raises_one_forced_card_and_deny_turns_search_off_without_a_request() {
    let run = run_search(Scenario {
        answer: Answer::Deny,
        ..Scenario::default()
    })
    .await;

    assert_eq!(run.cards.len(), 1);
    let card = &run.cards[0];
    assert!(card.force_prompt);
    assert!(card.approval_key.starts_with(CONSENT_APPROVAL_KEY_PREFIX));
    assert_eq!(card.approval_grouping_key, card.approval_key);
    let marker = &card.input["third_party_search"];
    assert_eq!(marker["version"], 1);
    assert_eq!(marker["selected"], "any");
    let ids: Vec<&str> = marker["providers"]
        .as_array()
        .expect("providers")
        .iter()
        .filter_map(|option| option["id"].as_str())
        .collect();
    assert_eq!(&ids[..4], ["any", "firecrawl", "duckduckgo", "bing"]);
    assert_eq!(card.input["query"], "rust let chains");

    declined(&run.result);
    assert_eq!(run.persisted.third_party, Some(SearchThirdParty::Off));
    assert_eq!(run.persisted.provider, None);
}

#[tokio::test]
async fn allowing_the_card_turns_search_on_and_searches_in_the_same_turn() {
    let run = run_search(Scenario::default()).await;

    assert_eq!(run.cards.len(), 1);
    assert!(attempted_host(&run.result).contains("api.firecrawl.dev"));
    assert_eq!(run.persisted.third_party, Some(SearchThirdParty::On));
    assert_eq!(run.persisted.provider, None);
}

#[tokio::test]
async fn a_provider_chosen_on_the_card_is_used_for_that_search() {
    let run = run_search(Scenario {
        pin_before_answer: Some(SearchProvider::Bing),
        ..Scenario::default()
    })
    .await;

    assert_eq!(run.cards.len(), 1);
    let message = attempted_host(&run.result);
    assert!(message.contains("bing.com"), "{message}");
    assert!(!message.contains("firecrawl"), "{message}");
    assert_eq!(run.persisted.third_party, Some(SearchThirdParty::On));
    assert_eq!(run.persisted.provider, Some(SearchProvider::Bing));
}

#[tokio::test]
async fn only_the_person_can_answer_the_card() {
    let run = run_search(Scenario {
        answer: Answer::AllowBy(ApprovalDecider::SessionRule),
        ..Scenario::default()
    })
    .await;

    assert_eq!(run.cards.len(), 1);
    let error = run.result.expect_err("an automatic allow runs no search");
    assert!(
        error.to_string().contains("needs the person's own answer"),
        "{error}"
    );
    assert_eq!(run.persisted, PersistedSearchChoice::default());
}

#[tokio::test]
async fn existing_search_setup_implies_consent() {
    let run = run_search(Scenario {
        config_toml: "[search]\nprovider = \"bing\"\n",
        ..Scenario::default()
    })
    .await;

    assert!(run.cards.is_empty());
    assert!(attempted_host(&run.result).contains("bing.com"));
    assert_eq!(run.persisted.third_party, None);
}

#[tokio::test]
async fn saved_choices_answer_without_a_card() {
    let on = run_search(Scenario {
        config_toml: "[search]\nthird_party = \"on\"\n",
        ..Scenario::default()
    })
    .await;
    assert!(on.cards.is_empty());
    assert!(attempted_host(&on.result).contains("api.firecrawl.dev"));

    let off = run_search(Scenario {
        config_toml: "[search]\nthird_party = \"off\"\nprovider = \"bing\"\n",
        ..Scenario::default()
    })
    .await;
    assert!(off.cards.is_empty());
    declined(&off.result);
}

#[tokio::test]
async fn unattended_turns_never_ask_and_still_honor_off() {
    let ask = run_search(Scenario {
        interactive: false,
        ..Scenario::default()
    })
    .await;
    assert!(ask.cards.is_empty());
    assert!(attempted_host(&ask.result).contains("api.firecrawl.dev"));
    assert_eq!(ask.persisted, PersistedSearchChoice::default());

    let off = run_search(Scenario {
        config_toml: "[search]\nthird_party = \"off\"\n",
        interactive: false,
        ..Scenario::default()
    })
    .await;
    assert!(off.cards.is_empty());
    declined(&off.result);
}
