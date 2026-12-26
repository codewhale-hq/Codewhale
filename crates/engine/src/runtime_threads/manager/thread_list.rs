use super::*;

impl RuntimeThreadManager {
    /// Read the store's indexes ahead of the reads that need them.
    ///
    /// Opening a thread is the first thing every client asks for and the last
    /// thing the store can answer cheaply: a reader has to learn which items
    /// each turn owns and which turns each thread owns, and nothing but a pass
    /// over the whole directory can tell it, because a filename carries only
    /// its own id. That pass is the same one every open and every thread-list
    /// refresh used to pay. Paid here, while the Runtime API is starting or
    /// before a terminal resume starts its deadline, it is paid once instead —
    /// and, because this is the deliberate path, the answers are also cached
    /// for the next process. See [`RuntimeThreadStore::cache_item_index`] and
    /// [`RuntimeThreadStore::cache_turn_index`].
    pub fn warm_thread_indexes(&self) -> Result<()> {
        // Cached as well as built: callers of this have decided the read is
        // worth paying for, so this is also what leaves the answers on disk for
        // the next process instead of paying them again.
        self.store
            .cache_item_index()
            .and(self.store.cache_turn_index())
    }

    /// Backwards-compatible name for [`Self::warm_thread_indexes`].
    pub fn warm_item_index(&self) -> Result<()> {
        self.warm_thread_indexes()
    }

    /// The [`ThreadListFacts`] for every id in `thread_ids`, read from each
    /// thread's own turns.
    ///
    /// `GET /v1/threads/summary` used to call [`Self::get_thread_detail`] once
    /// per row. Detail is a whole-store walk — `list_turns_for_thread` scans
    /// every turn record and `list_items_for_turns_map` scans every item record,
    /// because item filenames carry only the item id —
    /// so a listing of `T` threads cost `T x (N + M)` JSON reads and parses:
    /// ~25s for 72 threads against a 189MB store, measured 2026-09-17, which is
    /// the cheap end of the store growing. The next version harvested the same
    /// facts with one turns scan and one items scan (`T + N + M`), which still
    /// grew with the store's whole history on every refresh.
    ///
    /// This reads the turn index once (one turns-directory listing, plus a
    /// record read for turns no earlier process has seen; see
    /// [`RuntimeThreadStore::turn_ids_for_thread`]) and opens only the turns
    /// each row needs, stopping as soon as that row's facts are settled. Cost
    /// is bounded by the page — `T` rows and the handful of turns each one
    /// reads — rather than by the store's total turns and items. A turn that
    /// predates `item_ids` is resolved through the item index rather than an
    /// items-directory scan, so one old record no longer costs the whole store.
    ///
    /// This is a best-effort snapshot, and deliberately cheaper than detail in
    /// three ways: it takes no per-thread projection lock, and it does not flush
    /// recovery receipts or read the event cursor. A listing may therefore lag a
    /// turn that is mid-flight. That is the right trade for a list — the
    /// alternative is what made the call seconds-per-thread — and
    /// `pending_attention_count` still comes from live in-memory state, so
    /// attention grouping stays immediate. Callers wanting a consistent
    /// projection of one thread still want [`Self::get_thread_detail`].
    pub async fn thread_list_facts(
        &self,
        thread_ids: &[String],
    ) -> Result<HashMap<String, ThreadListFacts>> {
        if thread_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let wanted: HashSet<String> = thread_ids.iter().cloned().collect();

        let store = self.store.clone();
        let scanned = wanted.clone();
        let persisted = tokio::task::spawn_blocking(move || {
            const MAX_PROMPT_ITEMS_PER_PAGE: usize = 2_048;
            const MAX_PROMPT_ITEMS_PER_ROW: usize = 128;
            const MAX_PROMPT_TURNS: usize = 32;
            let prompt_item_budget =
                (MAX_PROMPT_ITEMS_PER_PAGE / scanned.len().max(1)).min(MAX_PROMPT_ITEMS_PER_ROW);

            struct RowFacts {
                latest_turn_status: Option<String>,
                latest_turn_imported: bool,
                latest_turn_input_summary: Option<String>,
                preview: Option<String>,
                newest_item_id: Option<String>,
                last_prompt_at: Option<DateTime<Utc>>,
            }

            let mut rows: HashMap<String, RowFacts> = HashMap::with_capacity(scanned.len());
            for thread_id in &scanned {
                // One thread's turns from the turn index, newest first. The
                // page reads each row's own turns instead of every turn in the
                // store, and stops as soon as this row's facts are settled.
                let turn_ids = store.turn_ids_for_thread(thread_id)?;
                let mut latest_turn: Option<TurnRecord> = None;
                let mut newest_item_id: Option<String> = None;
                let mut preview: Option<String> = None;
                let mut preview_settled = false;
                let mut last_prompt_at: Option<DateTime<Utc>> = None;
                let mut remaining_items = prompt_item_budget;
                let mut prompt_turns_checked = 0usize;
                let mut legacy_turn_ids: Vec<String> = Vec::new();

                for (position, turn_id) in turn_ids.iter().enumerate().rev() {
                    let turn = match store.load_turn(turn_id) {
                        Ok(turn) => turn,
                        Err(error) if store_record_missing(&error) => continue,
                        Err(error) => return Err(error),
                    };
                    if turn.thread_id != thread_id.as_str() {
                        continue;
                    }
                    if newest_item_id.is_none() {
                        newest_item_id = turn.item_ids.last().cloned();
                    }
                    if latest_turn.is_none() && runtime_usage_partition_parent(&turn).is_none() {
                        latest_turn = Some(turn.clone());
                    }
                    if last_prompt_at.is_none()
                        && prompt_turns_checked < MAX_PROMPT_TURNS
                        && remaining_items > 0
                    {
                        prompt_turns_checked += 1;
                        match store.latest_prompt_at_in_turn(&turn, &mut remaining_items) {
                            Ok(at) => last_prompt_at = at,
                            Err(_) => prompt_turns_checked = MAX_PROMPT_TURNS,
                        }
                    }
                    if !preview_settled {
                        if turn.item_ids.is_empty() {
                            // This turn and every turn older than it predate
                            // `item_ids`; the indexed legacy lookup answers
                            // them in one call without a directory scan.
                            legacy_turn_ids = turn_ids[..=position].to_vec();
                            preview_settled = true;
                        } else if let Some(text) = store.newest_message_text_in_turn(&turn)? {
                            preview = Some(text);
                            preview_settled = true;
                        }
                    }
                    let prompt_settled = last_prompt_at.is_some()
                        || prompt_turns_checked >= MAX_PROMPT_TURNS
                        || remaining_items == 0;
                    if latest_turn.is_some() && preview_settled && prompt_settled {
                        break;
                    }
                }
                if preview.is_none() && !legacy_turn_ids.is_empty() {
                    let legacy = store.newest_message_text_by_turn(&legacy_turn_ids)?;
                    preview = legacy_turn_ids
                        .iter()
                        .rev()
                        .find_map(|turn_id| legacy.get(turn_id).cloned());
                }
                rows.insert(
                    thread_id.clone(),
                    RowFacts {
                        latest_turn_status: latest_turn
                            .as_ref()
                            .map(|turn| format!("{:?}", turn.status).to_ascii_lowercase()),
                        latest_turn_imported: latest_turn
                            .as_ref()
                            .is_some_and(|turn| turn.imported_history),
                        latest_turn_input_summary: latest_turn.map(|turn| turn.input_summary),
                        preview,
                        newest_item_id,
                        last_prompt_at,
                    },
                );
            }
            Ok::<_, anyhow::Error>(rows)
        })
        .await
        .context("Runtime thread list scan task failed")??;

        let mut facts = HashMap::with_capacity(wanted.len());
        for thread_id in &wanted {
            let row = persisted.get(thread_id);
            let (pending_approvals, pending_user_inputs) =
                self.pending_requests_for_thread(thread_id);
            facts.insert(
                thread_id.clone(),
                ThreadListFacts {
                    latest_turn_status: row.and_then(|row| row.latest_turn_status.clone()),
                    latest_turn_imported: row.is_some_and(|row| row.latest_turn_imported),
                    latest_turn_input_summary: row
                        .and_then(|row| row.latest_turn_input_summary.clone()),
                    preview: row.and_then(|row| row.preview.clone()),
                    pending_attention_count: pending_approvals
                        .len()
                        .saturating_add(pending_user_inputs.len()),
                    newest_item_id: row.and_then(|row| row.newest_item_id.clone()),
                    last_prompt_at: row.and_then(|row| row.last_prompt_at),
                },
            );
        }
        Ok(facts)
    }
}
