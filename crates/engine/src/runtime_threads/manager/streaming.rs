use super::*;

impl RuntimeThreadManager {
    pub(super) async fn start_streaming_item(
        &self,
        thread_id: &str,
        turn_id: &str,
        kind: TurnItemKind,
    ) -> Result<Option<TurnItemRecord>> {
        let store = self.store.clone();
        let turn_id = turn_id.to_owned();
        let started = tokio::task::spawn_blocking(move || -> Result<_> {
            let _mutation = store.turn_mutation.lock();
            let mut turn = store.load_turn(&turn_id)?;
            if !turn.status.is_active_work() {
                return Ok(None);
            }
            let item = TurnItemRecord {
                schema_version: CURRENT_RUNTIME_SCHEMA_VERSION,
                id: runtime_record_id("item"),
                turn_id,
                kind,
                status: TurnItemLifecycleStatus::InProgress,
                summary: String::new(),
                detail: Some(String::new()),
                metadata: None,
                artifact_refs: Vec::new(),
                artifacts: Vec::new(),
                started_at: Some(Utc::now()),
                ended_at: None,
            };
            store.save_item(&item)?;
            turn.item_ids.push(item.id.clone());
            store.save_turn(&turn)?;
            Ok(Some(item))
        })
        .await
        .context("Streaming item start task failed")??;
        if let Some(item) = &started {
            self.emit_event(
                thread_id,
                Some(&item.turn_id),
                Some(&item.id),
                "item.started",
                json!({ "item": item }),
            )
            .await?;
        }
        Ok(started)
    }
}
