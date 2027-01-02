use super::*;
use crate::mcp::account_connector::AccountCard;
use crate::mcp::account_connector::stand_in::{
    AccountHome, AccountService, CONNECTOR_KEY, KEY_DOOR,
};
use crate::mcp::account_connector::{AccountConnectorsState, AccountGrantRequest, SERVER, listing};
use crate::runtime_threads::manager::ApprovalResponder;
use codewhale_runtime::credentials::context::McpAccountSource;

async fn started(
    manager: &RuntimeThreadManager,
    request: StartTurnRequest,
) -> Result<(
    ThreadRecord,
    TurnRecord,
    crate::core::engine::MockEngineHandle,
)> {
    let thread = manager
        .create_thread(CreateThreadRequest::default())
        .await?;
    let mut harness = install_mock_engine(manager, &thread.id).await;
    let turn = manager.start_turn(&thread.id, request).await?;
    assert!(matches!(
        harness.rx_op.recv().await,
        Some(Op::SendMessage(TurnSpec { .. }))
    ));
    Ok((thread, turn, harness))
}

fn said(account_connectors: Option<bool>) -> StartTurnRequest {
    StartTurnRequest {
        prompt: "use my mail".to_string(),
        account_connectors,
        ..Default::default()
    }
}

async fn finish(harness: &crate::core::engine::MockEngineHandle) -> Result<()> {
    harness
        .tx_event
        .send(EngineEvent::TurnComplete {
            error_source: None,
            source_accounting: false,
            turn_id: None,
            submission_id: None,
            compaction_id: None,
            usage: Usage::default(),
            parent_route_usage: Usage::default(),
            routed_usage_dropped_records: 0,
            status: TurnOutcomeStatus::Completed,
            error: None,
            tool_catalog: None,
            base_url: None,
        })
        .await?;
    Ok(())
}

#[tokio::test]
async fn a_turn_says_whether_it_may_use_the_owners_connectors() -> Result<()> {
    let manager = test_manager(test_runtime_dir())?;
    for (choice, withheld) in [(None, false), (Some(true), false), (Some(false), true)] {
        let (thread, turn, harness) = started(&manager, said(choice)).await?;
        let turns = &harness.handle.account_connectors;
        assert_eq!(turns.withheld(), withheld, "{choice:?}");
        finish(&harness).await?;
        wait_for_terminal_turn(&manager, &turn.id).await?;
        manager.start_turn(&thread.id, said(None)).await?;
        assert!(!turns.withheld(), "the next message starts afresh");
    }
    Ok(())
}

#[tokio::test]
async fn a_steer_can_only_take_the_connectors_away() -> Result<()> {
    let manager = test_manager(test_runtime_dir())?;
    for (choice, withheld) in [(None, false), (Some(true), false), (Some(false), true)] {
        let (thread, turn, mut harness) = started(&manager, said(None)).await?;
        let turns = harness.handle.account_connectors.clone();
        let steer = tokio::spawn({
            let manager = manager.clone();
            let (thread, turn) = (thread.id.clone(), turn.id.clone());
            async move {
                manager
                    .steer_turn(
                        &thread,
                        &turn,
                        SteerTurnRequest {
                            prompt: "and this".to_string(),
                            images: Vec::new(),
                            account_connectors: choice,
                        },
                    )
                    .await
            }
        });
        assert!(harness.rx_steer.recv().await.is_some());
        assert_eq!(turns.withheld(), withheld, "{choice:?}");
        steer.abort();
        finish(&harness).await?;
    }
    let (thread, turn, mut harness) = started(&manager, said(Some(false))).await?;
    let steer = tokio::spawn({
        let manager = manager.clone();
        async move {
            manager
                .steer_turn(
                    &thread.id,
                    &turn.id,
                    SteerTurnRequest {
                        prompt: "give them back".to_string(),
                        images: Vec::new(),
                        account_connectors: Some(true),
                    },
                )
                .await
        }
    });
    assert!(harness.rx_steer.recv().await.is_some());
    assert!(harness.handle.account_connectors.withheld());
    steer.abort();
    Ok(())
}

#[tokio::test]
async fn a_connector_card_reaches_clients_whole_and_always_is_kept_on_the_account() -> Result<()> {
    let manager = test_manager(test_runtime_dir())?;
    for (remember, can_always_allow) in [(false, true), (true, true), (true, false)] {
        let (thread, _turn, mut harness) = started(&manager, said(None)).await?;
        let sent = json!({"to": "pat@example.test"});
        let card = AccountCard::for_tests(can_always_allow).with_input(&sent);
        let key = AccountCard::key("call_mail");
        harness
            .tx_event
            .send(EngineEvent::ApprovalRequired {
                publication: None,
                approval_key: key.clone(),
                approval_grouping_key: key,
                id: "call_mail".to_string(),
                tool_name: "mcp_codewhale-account_mail__send".to_string(),
                description: card.description(),
                input: card.on(&sent),
                intent_summary: None,
                approval_force_prompt: true,
            })
            .await?;
        let approval_id = await_approval_identity(&manager, &thread.id, "call_mail").await?;
        let required = |manager: &RuntimeThreadManager, event: &str| -> Result<Value> {
            Ok(manager
                .events_since(&thread.id, None)?
                .into_iter()
                .rev()
                .find(|record| record.event == event)
                .context("missing event")?
                .payload)
        };
        let shown = required(&manager, "approval.required")?;
        assert_eq!(shown["approval_kind"], "account_connector");
        assert_eq!(shown["account_connector"]["connection"], "Mail (work)");
        assert_eq!(shown["account_connector"]["tool"], "Send an email");
        assert_eq!(shown["input"], sent);
        assert_eq!(
            shown["account_connector"]["sent"],
            json!(["to: pat@example.test"])
        );
        assert_eq!(shown["summary"], "Mail (work): Send an email");
        assert_eq!(shown["standing_rule_candidates"], json!([]));
        let detail = manager.get_thread_detail(&thread.id).await?;
        let pending = &detail.pending_approvals[0];
        assert_eq!(pending.account_connector, Some(card));
        assert_eq!(
            pending.shared_description(),
            (
                "Mail (work): Send an email.\nto: pat@example.test".to_string(),
                true
            )
        );
        assert!(manager.approval_is_for_account_connector(&approval_id));
        let answer = manager
            .deliver_approval_from(
                &approval_id,
                None,
                ExternalApprovalDecision::Allow { remember },
                Some(ApprovalResponder::Desktop),
            )
            .await;
        if remember && !can_always_allow {
            assert!(answer.is_err_and(|error| {
                error.is::<crate::runtime_threads::manager::StandingRuleIneligible>()
            }));
            continue;
        }
        assert!(answer?);
        assert_eq!(
            harness.recv_approval_event().await,
            Some(MockApprovalEvent::Approved {
                id: "call_mail".to_string()
            })
        );
        let decided = required(&manager, "approval.decided")?;
        assert_eq!(decided["remember"], remember);
        assert_eq!(decided["decided_by"], "user");
        if remember {
            assert_eq!(decided["remember_scope"], "account");
            assert_eq!(decided["grant_id"], "account-connector-always");
        } else {
            assert!(decided.get("remember_scope").is_none());
            assert_eq!(decided["grant_id"], Value::Null);
        }
        finish(&harness).await?;
        assert!(manager.approval_grants_for_thread(&thread.id).is_empty());
    }
    Ok(())
}

#[tokio::test]
async fn a_linked_device_cannot_allow_what_it_was_not_shown_in_full() -> Result<()> {
    let manager = test_manager(test_runtime_dir())?;
    let once = ExternalApprovalDecision::Allow { remember: false };
    for (body, allowed) in [
        ("x".repeat(10), true),
        ("x".repeat(20_000), false),
        ("password = correct-horse-battery".to_string(), false),
    ] {
        let register = || {
            manager.register_connector_approval_with_input_for_test(
                "thread",
                true,
                json!({"body": body.as_str()}),
            )
        };
        let (denied, mut no) = register();
        manager
            .deliver_approval_from(
                &denied,
                None,
                ExternalApprovalDecision::Deny { remember: false },
                Some(ApprovalResponder::LinkedDevice),
            )
            .await?;
        assert_eq!(
            no.try_recv()?,
            ExternalApprovalDecision::Deny { remember: false }
        );
        let (id, mut answer) = register();
        let always = manager
            .deliver_approval_from(
                &id,
                None,
                ExternalApprovalDecision::Allow { remember: true },
                Some(ApprovalResponder::LinkedDevice),
            )
            .await;
        assert!(always.is_err());
        let given = manager
            .deliver_approval_from(&id, None, once, Some(ApprovalResponder::LinkedDevice))
            .await;
        let shown = &body[..10];
        assert_eq!(given.is_ok(), allowed, "{shown}");
        assert_eq!(answer.try_recv().is_ok(), allowed, "{shown}");
    }
    Ok(())
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn a_lent_key_serves_every_folder_at_once_and_a_restart_forgets_it() -> Result<()> {
    let service = AccountService::start().await;
    let home = AccountHome::new(&service);
    service.accept(CONNECTOR_KEY);
    let data = home.path().join("runtime");
    let manager = test_manager(data.clone())?;
    let before = manager.workspace_mcp_auth_context(Path::new("before"));
    assert_eq!(
        listing(before.as_ref(), true).state,
        AccountConnectorsState::SignedOut
    );
    manager.account_grants().put(AccountGrantRequest {
        url: format!("{}{KEY_DOOR}", service.url()),
        token: CONNECTOR_KEY.to_owned().into(),
        expires_at: (Utc::now() + chrono::Duration::hours(1)).to_rfc3339(),
        revision: "key_1".into(),
    })?;
    for folder in ["before", "after"] {
        let context = manager.workspace_mcp_auth_context(Path::new(folder));
        assert_eq!(
            listing(context.as_ref(), true).source,
            Some(McpAccountSource::Granted)
        );
        let mut pool = crate::mcp::McpPool::new_with_auth_context(Default::default(), context);
        assert!(pool.connect_all().await.is_empty());
        assert!(pool.connected_servers().contains(&SERVER));
    }
    drop(before);
    drop(manager);
    let restarted = test_manager(data)?;
    let context = restarted.workspace_mcp_auth_context(Path::new("after"));
    assert_eq!(
        listing(context.as_ref(), true).state,
        AccountConnectorsState::SignedOut
    );
    Ok(())
}
