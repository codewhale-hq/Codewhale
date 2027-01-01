use super::*;
use crate::llm_client::LlmError;
use Reply::*;
use codewhale_runtime::turn_budget::StreamRetryLimits;

#[derive(Debug, Clone, Copy)]
enum Reply {
    Partial,
    ReasoningDrop,
    ToolDrop,
    Empty,
    Reasoning,
    Server,
    Unknown,
    Write,
    Read,
    Refused,
    Echo,
    Answer,
}

fn client_for(replies: &'static [Reply]) -> Arc<ScriptedStreamClient> {
    Arc::new(ScriptedStreamClient {
        calls: AtomicUsize::new(0),
        script: Box::new(move |call| {
            let events = match replies[call] {
                Partial => {
                    return Ok(vec![
                        Ok(canned::message_start("dropped")),
                        Ok(canned::text_block_start(0)),
                        Ok(canned::text_delta(0, "first")),
                        Err(anyhow::anyhow!(
                            "Stream read error: error decoding response body"
                        )),
                    ]);
                }
                ReasoningDrop | ToolDrop => {
                    let mut events = vec![
                        Ok(canned::message_start("dropped")),
                        Ok(StreamEvent::ContentBlockStart {
                            index: 0,
                            content_block: codewhale_models::ContentBlockStart::Thinking {
                                thinking: String::new(),
                            },
                        }),
                        Ok(canned::thinking_delta(0, "planning the next command")),
                    ];
                    if matches!(replies[call], ToolDrop) {
                        events.extend([
                            Ok(canned::block_stop(0)),
                            Ok(canned::tool_use_block_start(1, "cut-off", WRITE_TOOL)),
                            Ok(canned::tool_input_delta(1, r#"{"path":"opt"#)),
                        ]);
                    }
                    events.push(Err(anyhow::anyhow!(
                        "Chat Completions stream closed before [DONE] or finish_reason"
                    )));
                    return Ok(events);
                }
                Empty => empty_clean_stop_turn(),
                Reasoning => vec![
                    canned::message_start("thinking"),
                    StreamEvent::ContentBlockStart {
                        index: 0,
                        content_block: codewhale_models::ContentBlockStart::Thinking {
                            thinking: String::new(),
                        },
                    },
                    canned::thinking_delta(0, "fixture"),
                    canned::block_stop(0),
                    canned::message_delta("stop", None),
                    canned::message_stop(),
                ],
                Server => return Err(LlmError::from_http_response(503, "unavailable").into()),
                Unknown => {
                    return Err(LlmError::NetworkError(
                        "Request failed: error sending request".into(),
                    )
                    .into());
                }
                Write => canned::tool_call_turn("same-id", WRITE_TOOL, "{}"),
                Read => {
                    canned::tool_call_turn("read-evidence", "read", r#"{"path":"evidence.txt"}"#)
                }
                Refused => {
                    return Err(LlmError::RateLimited {
                        message: "synthetic refusal".into(),
                        retry_after: Some(Duration::from_millis(1)),
                    }
                    .into());
                }
                Echo => canned::simple_text_turn("first"),
                Answer => canned::simple_text_turn("first answer"),
            };
            Ok(events.into_iter().map(Ok).collect())
        }),
    })
}

async fn run_step(
    replies: &'static [Reply],
    limit: u32,
    expected: TurnOutcomeStatus,
    writes: usize,
) -> Vec<Event> {
    let workspace = tempdir().unwrap();
    let client = client_for(replies);
    let config = EngineConfig {
        stream_retry_limits: StreamRetryLimits {
            partial_output_retries: limit,
            unknown_outcome_retries: limit,
            server_error_retries: limit,
            ..Default::default()
        },
        ..deterministic_engine_config(workspace.path())
    };
    let (mut engine, handle) =
        Engine::new_with_model_client(config, &Config::default(), client.clone());
    engine.session.auto_approve = true;
    let executions = Arc::new(AtomicUsize::new(0));
    let surface = write_surface(&engine, workspace.path(), executions.clone());
    let mut turn = crate::core::turn::TurnContext::new(6);
    let (status, error) = engine.run_turn(&mut turn, surface, None, None).await;
    assert_eq!(status, expected, "{replies:?} {error:?}");
    assert_eq!(
        client.calls.load(Ordering::SeqCst),
        replies.len(),
        "{replies:?}"
    );
    assert_eq!(executions.load(Ordering::SeqCst), writes, "{replies:?}");
    drain_events(&handle).await
}

#[tokio::test]
async fn a_step_cut_off_before_any_answer_is_asked_again() {
    for (replies, writes) in [
        (&[ReasoningDrop, Answer][..], 0),
        (&[ToolDrop, Answer], 0),
        (&[ToolDrop, Write, Answer], 1),
        (&[Write, ToolDrop, Answer], 1),
        (&[ReasoningDrop, Write, ToolDrop, Answer], 1),
    ] {
        let events = run_step(replies, 1, TurnOutcomeStatus::Completed, writes).await;
        assert!(events.iter().any(|event| matches!(event,
            Event::Status { message } if message.starts_with("Retry attempt: stream-partial-output 1/1;"))));
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, Event::Error { .. })),
            "{replies:?}: {events:?}"
        );
    }
    for replies in [&[ReasoningDrop, ReasoningDrop][..], &[ToolDrop, ToolDrop]] {
        let events = run_step(replies, 1, TurnOutcomeStatus::Failed, 0).await;
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, Event::Error { .. }))
                .count(),
            1,
            "{replies:?}"
        );
    }
    run_step(&[ToolDrop], 0, TurnOutcomeStatus::Failed, 0).await;
}

#[tokio::test]
async fn empty_replies_never_restore_spent_response_retries() {
    for replies in [
        &[Partial, Empty, Partial][..],
        &[Unknown, Reasoning, Unknown],
        &[Server, Empty, Server],
        &[Server, Partial, Unknown, Empty, Server],
    ] {
        let events = run_step(replies, 1, TurnOutcomeStatus::Failed, 0).await;
        assert!(!events.iter().any(|event| matches!(event,
            Event::Status { message } if message.starts_with("Retry recovery: stream-"))));
    }
    run_step(&[Partial], 0, TurnOutcomeStatus::Failed, 0).await;
}

#[tokio::test]
async fn empty_replies_preserve_the_action_replay_guard() {
    for replies in [
        &[Write, Partial, Empty, Write][..],
        &[Write, Partial, Reasoning, Write],
        &[Write, Unknown, Empty, Write],
    ] {
        let events = run_step(replies, 1, TurnOutcomeStatus::Failed, 1).await;
        assert!(events.iter().any(|event| matches!(event,
            Event::ToolCallComplete { result, .. } if not_started(result))));
    }
}

#[tokio::test]
async fn accepted_tool_steps_restore_response_retries() {
    for replies in [
        &[Partial, Write, Partial, Answer][..],
        &[Unknown, Write, Unknown, Answer],
        &[Server, Write, Server, Answer],
    ] {
        let events = run_step(replies, 1, TurnOutcomeStatus::Completed, 1).await;
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event,
            Event::Status { message } if message.starts_with("Retry recovery: stream-")))
                .count(),
            2
        );
    }
}

#[tokio::test]
async fn empty_replies_keep_partial_text_until_an_answer_recovers() {
    let events = run_step(
        &[Partial, Empty, Reasoning, Answer],
        1,
        TurnOutcomeStatus::Completed,
        0,
    )
    .await;
    let mut output = String::new();
    let mut recoveries = 0;
    for event in events {
        match event {
            Event::MessageDelta { content, .. } => output.push_str(&content),
            Event::Status { message }
                if message.starts_with("Retry recovery: stream-partial-output") =>
            {
                assert_eq!(output, "first answer");
                recoveries += 1;
            }
            _ => {}
        }
    }
    assert_eq!(recoveries, 1);
    assert_eq!(output, "first answer");
}

#[tokio::test]
async fn exact_repeat_is_a_complete_answer_without_a_second_delta() {
    let events = run_step(&[Partial, Empty, Echo], 1, TurnOutcomeStatus::Completed, 0).await;
    let output = events
        .iter()
        .filter_map(|event| match event {
            Event::MessageDelta { content, .. } => Some(content.as_str()),
            _ => None,
        })
        .collect::<String>();
    assert_eq!(output, "first");
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, Event::Status { message }
        if message.starts_with("Retry recovery: stream-partial-output ")))
            .count(),
        1
    );
}

#[tokio::test]
async fn empty_and_reasoning_only_reprompts_remain_bounded_together() {
    run_step(
        &[Empty, Server, Reasoning, Empty, Reasoning, Empty],
        1,
        TurnOutcomeStatus::Failed,
        0,
    )
    .await;
}

#[tokio::test(flavor = "current_thread")]
async fn worker_retry_state_survives_empty_replies_until_an_accepted_tool_step() {
    use crate::tools::subagent::{SubAgentStatus, engine::drive_child_actor};
    for (replies, completed) in [
        (&[Refused, Empty, Refused, Reasoning, Refused][..], false),
        (
            &[Refused, Empty, Refused, Read, Refused, Refused, Answer][..],
            true,
        ),
    ] {
        let dir = tempdir().unwrap();
        let _home = crate::test_support::SealedHome::at(dir.path());
        std::fs::write(dir.path().join("evidence.txt"), "sample").unwrap();
        let (mut core, handle, job, _) =
            super::super::child_host::actor_fixture(dir.path(), Vec::new(), 6).await;
        let client = client_for(replies);
        core.model_client = Some(client.clone());
        let (_input_tx, input_rx) = tokio::sync::mpsc::unbounded_channel();
        let result = tokio::time::timeout(
            Duration::from_secs(30),
            drive_child_actor(core, handle, job, input_rx),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(
            client.calls.load(Ordering::SeqCst),
            replies.len(),
            "{replies:?} {:?}",
            result.status
        );
        if completed {
            assert_eq!(result.status, SubAgentStatus::Completed);
        } else {
            assert!(
                matches!(result.status, SubAgentStatus::Interrupted(_)),
                "{:?}",
                result.status
            );
            assert!(result.checkpoint.is_some());
        }
    }
}
