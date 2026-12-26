use super::*;
use crate::runtime_api::fleet::{
    load_fleet_event_replay_incremental, replay_live_fleet_events_with_tail,
};
use axum::response::IntoResponse;
use codewhale_engine::fleet::ledger::{FleetEventReplayTail, FleetLedger};

async fn render_sse_event(event: axum::response::sse::Event) -> Result<String> {
    let response = axum::response::Sse::new(futures_util::stream::once(async move {
        Ok::<_, std::convert::Infallible>(event)
    }))
    .into_response();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await?;
    Ok(String::from_utf8(bytes.to_vec())?)
}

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

#[tokio::test]
async fn live_stream_pages_with_has_more_and_signals_cursor_unavailable_after_longer_compaction()
-> Result<()> {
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
        "id": "fleet-paged",
        "name": "Paged",
        "status": "queued",
        "created_at": "2026-01-01T00:00:00Z",
        "task_specs": [{"id": "task", "name": "Task", "instructions": "Review"}],
    }))?)?;
    let run_id = FleetRunId::from("fleet-paged".to_string());
    let appends = subscribe_fleet_ledger_appends(&fleet_ledger_path(&workspace));
    let wake = Box::pin(appends.clone().notified_owned());
    let (initial, tail) = load_fleet_event_replay_incremental(
        state.clone(),
        FleetEventReplayTail::default(),
        run_id.clone(),
        None,
        2,
    )
    .await
    .map_err(|error| anyhow::anyhow!("initial incremental Fleet replay failed: {error}"))?;
    let mut stream = Box::pin(replay_live_fleet_events_with_tail(
        state, run_id, None, 2, initial, tail, appends, wake,
    ));

    let created = render_sse_event(stream.next().await.context("missing run.created")??).await?;
    assert!(created.contains("event: fleet.run.created"), "{created}");

    for seq in 1..=5_u64 {
        ledger.append_event(serde_json::from_value(json!({
            "seq": seq,
            "run_id": "fleet-paged",
            "worker_id": "worker",
            "task_id": "task",
            "timestamp": format!("2026-01-01T00:00:{seq:02}Z"),
            "state": "running",
        }))?)?;
    }
    for seq in 1..=5_u64 {
        let frame = tokio::time::timeout(FLEET_SSE_FALLBACK_POLL.mul_f32(0.8), stream.next())
            .await
            .with_context(|| format!("paged event {seq} waited for fallback poll"))?
            .context("Fleet stream ended early during has_more paging")??;
        let rendered = render_sse_event(frame).await?;
        assert!(
            rendered.contains("event: fleet.worker.running"),
            "unexpected frame {seq}: {rendered}"
        );
        assert!(
            rendered.contains(&format!("\"worker_seq\":{seq}")),
            "missing worker_seq {seq}: {rendered}"
        );
    }

    let before_compact_len = fs::metadata(fleet_ledger_path(&workspace))?.len();
    ledger.compact()?;
    for seq in 6..=20_u64 {
        ledger.append_event(serde_json::from_value(json!({
            "seq": seq,
            "run_id": "fleet-paged",
            "worker_id": "worker",
            "task_id": "task",
            "timestamp": format!("2026-01-01T00:00:{seq:02}Z"),
            "state": "running",
        }))?)?;
    }
    let compacted_len = fs::metadata(fleet_ledger_path(&workspace))?.len();
    assert!(
        compacted_len > before_compact_len,
        "compacted file ({compacted_len}) must exceed previous offset ({before_compact_len})"
    );

    let frame = tokio::time::timeout(FLEET_SSE_FALLBACK_POLL.mul_f32(0.8), stream.next())
        .await
        .context("compacted replacement waited for fallback poll")?
        .context("Fleet stream ended before cursor_unavailable")??;
    let rendered = render_sse_event(frame).await?;
    assert!(
        rendered.contains("event: fleet.replay.cursor_unavailable"),
        "expected cursor_unavailable frame, got: {rendered}"
    );
    assert!(
        stream.next().await.is_none(),
        "stream should close after cursor_unavailable"
    );
    Ok(())
}
