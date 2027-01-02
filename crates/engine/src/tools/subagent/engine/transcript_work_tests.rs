use super::*;
use crate::tools::handle::HandleValue;
use codewhale_models::Role;
use std::hint::black_box;

const CHILDREN: usize = 8;
const MESSAGES: usize = 120;
const BODY: usize = 16 * 1024;

#[derive(Clone, Copy, PartialEq)]
enum Work {
    EveryMessageThreePasses,
    EveryMessage,
    Throttled,
}

fn lookup(agent_id: &str) -> VarHandle {
    VarHandle {
        kind: "var_handle".into(),
        session_id: format!("agent:{agent_id}"),
        name: "full_transcript".into(),
        type_name: String::new(),
        length: 0,
        repr_preview: String::new(),
        sha256: String::new(),
    }
}

async fn child(manager: &SharedSubAgentManager, root: &std::path::Path) -> Arc<ChildJob> {
    let agent_id = manager
        .write()
        .await
        .insert_test_running_agent("transcript-work", root);
    let mut runtime = super::super::tests::stub_runtime();
    runtime.manager = manager.clone();
    runtime.context = ToolContext::new(root.to_path_buf());
    let authority = ChildAuthority::capture(
        runtime,
        FleetRole::Worker,
        agent_id,
        "transcript-work".into(),
        None,
    );
    ChildJob::admitted(
        authority,
        SubAgentAssignment::new("measure".into(), None),
        Instant::now(),
        u32::MAX,
        false,
        None,
    )
    .await
    .unwrap()
}

async fn payload(job: &ChildJob) -> Value {
    let store = job
        .authority
        .runtime
        .context
        .runtime
        .handle_store
        .lock()
        .await;
    match &store
        .get(&lookup(&job.authority.owner_agent_id))
        .expect("transcript handle")
        .value
    {
        HandleValue::Json(payload) => payload.clone(),
        HandleValue::Text(_) => panic!("full transcript handle is JSON"),
    }
}

async fn run(work: Work) -> (Vec<Duration>, usize) {
    let root = tempfile::tempdir().unwrap();
    let manager = new_shared_subagent_manager(root.path().to_path_buf(), CHILDREN);
    let mut jobs = Vec::new();
    for _ in 0..CHILDREN {
        jobs.push((child(&manager, root.path()).await, AppendLog::default()));
    }
    let mut elapsed = Vec::new();
    let mut published = 0;
    for index in 0..MESSAGES {
        for (job, log) in &mut jobs {
            log.push(Message {
                role: if index % 2 == 0 {
                    Role::User
                } else {
                    Role::Assistant
                },
                content: vec![ContentBlock::Text {
                    text: format!("{index:04} \"") + &"line of output\n".repeat(BODY / 15),
                    cache_control: None,
                }],
            });
            if work != Work::Throttled {
                job.running_transcript.lock().await.published_at = None;
            }
            let last = job.running_transcript.lock().await.published_at;
            let start = Instant::now();
            job.project(log, u32::try_from(index).unwrap())
                .await
                .unwrap();
            let mut spent = start.elapsed();
            if work == Work::EveryMessageThreePasses {
                let payload = payload(job).await;
                let start = Instant::now();
                black_box(payload.to_string());
                black_box(serde_json::to_vec(&payload).unwrap());
                spent += start.elapsed();
            }
            elapsed.push(spent);
            published += usize::from(job.running_transcript.lock().await.published_at != last);
        }
    }
    for (job, log) in &jobs {
        job.finish_projected(
            log,
            u32::try_from(MESSAGES).unwrap(),
            SubAgentStatus::Completed,
            Some("done".into()),
            None,
        )
        .await
        .unwrap();
        let end = payload(job).await;
        assert_eq!(end["status"], json!("completed"));
        assert_eq!(end["message_count"], json!(MESSAGES));
        let last = end["messages"].as_array().unwrap().last().unwrap();
        assert!(last.to_string().contains(&format!("{:04} ", MESSAGES - 1)));
    }
    (elapsed, published)
}

#[tokio::test]
#[allow(
    clippy::print_stdout,
    reason = "Isolated benchmark output with --nocapture"
)]
async fn child_message_transcript_work_measurement() {
    let total = CHILDREN * MESSAGES;
    println!(
        "{CHILDREN} running children, {MESSAGES} messages of {} KiB each",
        BODY / 1024
    );
    for (work, name) in [
        (
            Work::EveryMessageThreePasses,
            "0.10.6: publish per message, three serializations",
        ),
        (
            Work::EveryMessage,
            "one serialization, publish per message (messages at least 2 s apart)",
        ),
        (
            Work::Throttled,
            "0.10.7 burst: one serialization, throttled",
        ),
    ] {
        let (mut elapsed, published) = run(work).await;
        if work == Work::Throttled {
            assert!(published < total, "{published} of {total}");
        } else {
            assert_eq!(published, total);
        }
        let sum = elapsed.iter().sum::<Duration>();
        elapsed.sort_unstable();
        println!(
            "{name}: published={published} total_ms={} median_us={} p95_us={}",
            sum.as_millis(),
            elapsed[total / 2].as_micros(),
            elapsed[total * 95 / 100].as_micros()
        );
    }
}
