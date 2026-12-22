use super::*;
use codewhale_engine::fleet::ledger::FleetLedger;

#[tokio::test]
async fn an_event_saved_while_frames_are_sent_does_not_wait_for_the_fallback() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    let workspace = root.join("workspace");
    fs::create_dir_all(&workspace)?;
    let (state_tx, state_rx) = oneshot::channel();
    let Some(_server) = build_test_server(
        root.join("runtime"),
        root.join("sessions"),
        None,
        false,
        workspace.clone(),
        TestServerOverrides {
            state_handle: Some(state_tx),
            ..Default::default()
        },
    )
    .await?
    else {
        return Ok(());
    };
    let state = state_rx.await?;
    let ledger = FleetLedger::open(&workspace)?;
    ledger.create_run(&serde_json::from_value(json!({
        "id": "fleet-stream",
        "name": "Stream",
        "status": "queued",
        "created_at": "2026-01-01T00:00:00Z",
        "task_specs": [{"id": "task", "name": "Task", "instructions": "Review"}],
    }))?)?;
    let run_id = FleetRunId::from("fleet-stream".to_string());
    let saved = load_fleet_event_replay(state.clone(), run_id.clone(), None, 100)
        .await
        .map_err(|_| anyhow::anyhow!("initial Fleet replay failed"))?;
    let after = saved.events.last().map(|event| event.cursor.clone());
    let appends = subscribe_fleet_ledger_appends(&fleet_ledger_path(&workspace));
    let wake = Box::pin(appends.clone().notified_owned());
    let mut stream = Box::pin(replay_live_fleet_events(
        state,
        run_id.clone(),
        after,
        100,
        FleetEventReplay {
            run_id,
            events: Vec::new(),
            has_more: false,
            history_truncated: true,
            next_cursor: None,
        },
        appends,
        wake,
    ));
    let _ = stream.next().await.context("no truncation frame")??;
    ledger.append_event(serde_json::from_value(json!({
        "seq": 1,
        "run_id": "fleet-stream",
        "worker_id": "worker",
        "task_id": "task",
        "timestamp": "2026-01-01T00:00:01Z",
        "state": "starting",
    }))?)?;
    let _ = tokio::time::timeout(FLEET_SSE_FALLBACK_POLL.mul_f32(0.8), stream.next())
        .await
        .context("the event waited for the fallback poll")?
        .context("the Fleet stream ended")??;
    Ok(())
}
