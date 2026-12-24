use std::collections::HashSet;
use std::path::{Path, PathBuf};

use codewhale_engine::runtime_threads::RuntimeEventRecord;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{
    PendingCursorRepair, RELAY_ENVELOPE_OVERHEAD_BYTES, RELAY_OFFSET_SCAN_LIMIT, RelayJournalUsage,
    RelayState, RelayThreadBinding, RuntimeChatControlScope, RuntimeChatProjection,
    RuntimeChatPrompt, RuntimeChatRelayHost, ThreadReadCursor, validate_fingerprint,
};

#[derive(Debug, Clone, Copy)]
pub(crate) struct RelayJournalBudget {
    pub(crate) max_events: usize,
    pub(crate) max_bytes: usize,
    pub(crate) reserved_integrity_events: usize,
    pub(crate) reserved_integrity_bytes: usize,
    pub(crate) used_events: usize,
    pub(crate) used_bytes: usize,
    pub(crate) next_seq: u64,
}

impl RelayJournalBudget {
    pub(crate) fn for_relay(
        max_events: usize,
        max_bytes: usize,
        reserved_integrity_events: usize,
        reserved_integrity_bytes: usize,
        usage: &RelayJournalUsage,
        host: &RuntimeChatRelayHost,
    ) -> Self {
        let (claimed_events, claimed_bytes) = host.claimed_usage();
        let (journal_events, journal_bytes, next_seq) = usage.snapshot();
        Self {
            max_events,
            max_bytes,
            reserved_integrity_events,
            reserved_integrity_bytes,
            used_events: journal_events.saturating_add(claimed_events),
            used_bytes: journal_bytes.saturating_add(claimed_bytes),
            next_seq,
        }
    }

    #[cfg(test)]
    pub(crate) fn unlimited() -> Self {
        Self {
            max_events: usize::MAX,
            max_bytes: usize::MAX,
            reserved_integrity_events: 0,
            reserved_integrity_bytes: 0,
            used_events: 0,
            used_bytes: 0,
            next_seq: 1,
        }
    }

    pub(crate) fn caps(&self, integrity: bool) -> (usize, usize) {
        if integrity {
            (self.max_events, self.max_bytes)
        } else {
            (
                self.max_events
                    .saturating_sub(self.reserved_integrity_events),
                self.max_bytes.saturating_sub(self.reserved_integrity_bytes),
            )
        }
    }

    pub(crate) fn can_reserve(&self, encoded_len: usize, integrity: bool) -> bool {
        let (event_cap, byte_cap) = self.caps(integrity);
        self.used_events < event_cap && self.used_bytes.saturating_add(encoded_len) <= byte_cap
    }

    pub(crate) fn try_reserve(&mut self, encoded_len: usize, integrity: bool) -> bool {
        if self.can_reserve(encoded_len, integrity) {
            self.used_events = self.used_events.saturating_add(1);
            self.used_bytes = self.used_bytes.saturating_add(encoded_len);
            self.next_seq = self.next_seq.saturating_add(1);
            true
        } else {
            false
        }
    }

    pub(crate) fn try_grow_last(
        &mut self,
        old_len: usize,
        new_len: usize,
        integrity: bool,
    ) -> bool {
        let (_, byte_cap) = self.caps(integrity);
        let updated = self
            .used_bytes
            .saturating_sub(old_len)
            .saturating_add(new_len);
        if updated <= byte_cap {
            self.used_bytes = updated;
            true
        } else {
            false
        }
    }
}

pub(crate) fn projection_is_integrity_critical(event: &str) -> bool {
    matches!(
        event,
        "turn.completed"
            | "review.completed"
            | "approval.required"
            | "approval.resolved"
            | "item.failed"
            | "session.snapshot"
            | "runtime.catalog"
    )
}

pub(crate) fn estimated_projection_bytes(projection: &RuntimeChatProjection) -> usize {
    let payload_len = serde_json::to_vec(&projection.payload)
        .map(|body| body.len())
        .unwrap_or(usize::MAX / 2);
    payload_len
        .saturating_add(projection.source_event_id.len())
        .saturating_add(projection.virtual_thread_id.len())
        .saturating_add(projection.virtual_turn_id.len())
        .saturating_add(projection.timestamp.len())
        .saturating_add(RELAY_ENVELOPE_OVERHEAD_BYTES)
}

pub(crate) fn encoded_projection_wire_bytes(projection: &RuntimeChatProjection, seq: u64) -> usize {
    serde_json::to_vec(&json!({
        "schema_version": 2,
        "seq": seq,
        "event": projection.event,
        "kind": projection.event,
        "thread_id": projection.virtual_thread_id,
        "turn_id": projection.virtual_turn_id,
        "source_event_id": projection.source_event_id,
        "timestamp": projection.timestamp,
        "payload": projection.payload,
    }))
    .map(|body| body.len())
    .unwrap_or(usize::MAX / 2)
}

pub(crate) fn clamp_runtime_chat_envelope(
    projection: &RuntimeChatProjection,
    seq: u64,
    max_bytes: usize,
    envelope: &mut Value,
) {
    let encoded_len = serde_json::to_vec(envelope)
        .map(|body| body.len())
        .unwrap_or(usize::MAX);
    if encoded_len > max_bytes {
        let mut clamped = projection.clone();
        if clamp_delta_projection(&mut clamped, seq, max_bytes) {
            envelope["payload"] = clamped.payload;
        }
    }
}

pub(crate) fn clamp_delta_projection(
    projection: &mut RuntimeChatProjection,
    seq: u64,
    max_bytes: usize,
) -> bool {
    if projection.event != "item.delta"
        || projection.payload.get("kind").and_then(Value::as_str) != Some("agent_message")
    {
        return false;
    }
    let Some(delta) = projection
        .payload
        .get("delta")
        .and_then(Value::as_str)
        .map(str::to_string)
    else {
        return false;
    };
    let suffix = "\n[truncated]";
    let measure = |candidate_delta: &str| {
        let mut probe = projection.clone();
        probe.payload = json!({ "kind": "agent_message", "delta": candidate_delta });
        encoded_projection_wire_bytes(&probe, seq)
    };
    if measure("") > max_bytes {
        return false;
    }
    let active_suffix = if measure(suffix) <= max_bytes {
        suffix
    } else {
        ""
    };
    let mut boundaries: Vec<usize> = delta.char_indices().map(|(idx, _)| idx).collect();
    boundaries.push(delta.len());
    let mut lo = 0usize;
    let mut hi = boundaries.len() - 1;
    let mut best = 0usize;
    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let end = boundaries[mid];
        let candidate = format!("{}{active_suffix}", &delta[..end]);
        if measure(&candidate) <= max_bytes {
            best = end;
            lo = mid + 1;
        } else if mid == 0 {
            break;
        } else {
            hi = mid - 1;
        }
    }
    projection.payload = json!({
        "kind": "agent_message",
        "delta": format!("{}{active_suffix}", &delta[..best]),
    });
    true
}

pub(crate) fn coalesce_delta_envelope(
    envelope: &Value,
    turn_id: &str,
    content: &str,
    delta_byte_cap: usize,
) -> Option<(Value, usize)> {
    if envelope.get("turn_id").and_then(Value::as_str) != Some(turn_id) {
        return None;
    }
    let existing = envelope.pointer("/payload/delta").and_then(Value::as_str)?;
    let mut candidate = envelope.clone();
    candidate["payload"]["delta"] = Value::String(format!("{existing}{content}"));
    let encoded_len = serde_json::to_vec(&candidate)
        .map(|body| body.len())
        .unwrap_or(usize::MAX);
    (encoded_len <= delta_byte_cap).then_some((candidate, encoded_len))
}

pub(super) enum ProjectionDecision {
    Project(Box<RuntimeChatProjection>),
    Skip,
    WaitForTurnBinding,
}

pub(super) fn project_native_event(
    binding: &RelayThreadBinding,
    event: &RuntimeEventRecord,
) -> ProjectionDecision {
    let Some(native_turn_id) = event.turn_id.as_deref() else {
        return ProjectionDecision::Skip;
    };
    let Some((virtual_turn_id, turn_binding)) = binding
        .turns
        .iter()
        .find(|(_, turn)| turn.native_turn_id == native_turn_id)
    else {
        return ProjectionDecision::WaitForTurnBinding;
    };
    let base = || RuntimeChatProjection {
        run_id: binding.run_id.clone(),
        native_thread_id: binding.native_thread_id.clone(),
        native_seq: event.seq,
        source_event_id: source_event_id(&binding.native_thread_id, event.seq),
        virtual_thread_id: binding.virtual_thread_id.clone(),
        virtual_turn_id: virtual_turn_id.clone(),
        event: "",
        timestamp: event.timestamp.to_rfc3339(),
        payload: Value::Null,
        claim_generation: 0,
    };
    match event.event.as_str() {
        "turn.started" => {
            let mut projection = base();
            projection.event = "turn.started";
            projection.payload = json!({
                "turn": {
                    "model": event.payload.pointer("/turn/effective_model")
                        .and_then(Value::as_str)
                        .unwrap_or(binding.model.as_str()),
                    "mode": "chat",
                },
            });
            ProjectionDecision::Project(Box::new(projection))
        }
        "item.delta"
            if event.payload.get("kind").and_then(Value::as_str) == Some("agent_message") =>
        {
            let Some(delta) = event.payload.get("delta").and_then(Value::as_str) else {
                return ProjectionDecision::Skip;
            };
            let mut projection = base();
            projection.event = "item.delta";
            projection.payload = json!({ "kind": "agent_message", "delta": delta });
            ProjectionDecision::Project(Box::new(projection))
        }
        "item.completed" => {
            let Some(expected_fingerprint) = turn_binding.review_request_fingerprint.as_deref()
            else {
                return ProjectionDecision::Skip;
            };
            let Some(item) = event.payload.get("item") else {
                return ProjectionDecision::Skip;
            };
            let Some(metadata) = item.get("metadata") else {
                return ProjectionDecision::Skip;
            };
            let Some(operation) = metadata.get("review_operation") else {
                return ProjectionDecision::Skip;
            };
            if item.get("kind").and_then(Value::as_str) != Some("tool_call")
                || item.get("status").and_then(Value::as_str) != Some("completed")
                || metadata.get("tool_name").and_then(Value::as_str) != Some("review")
                || metadata.get("is_error").and_then(Value::as_bool) != Some(false)
                || !metadata
                    .get("tool_result_for")
                    .and_then(Value::as_str)
                    .is_some_and(|value| !value.is_empty())
                || operation.get("version").and_then(Value::as_u64) != Some(1)
                || operation.get("source").and_then(Value::as_str) != Some("codewhale.review_core")
                || operation.get("request_fingerprint").and_then(Value::as_str)
                    != Some(expected_fingerprint)
                || operation.get("complete").and_then(Value::as_bool) != Some(true)
                || operation.get("outcome").and_then(Value::as_str) != Some("completed")
            {
                return ProjectionDecision::Skip;
            }
            let Some(detail) = item.get("detail").and_then(Value::as_str).filter(|value| {
                value.len() <= codewhale_engine::core::engine::review::MAX_RESULT_BYTES
            }) else {
                return ProjectionDecision::Skip;
            };
            let Ok(output) = serde_json::from_str::<Value>(detail) else {
                return ProjectionDecision::Skip;
            };
            let mut projection = base();
            projection.event = "review.completed";
            projection.payload = json!({ "review": { "operation": operation, "output": output } });
            ProjectionDecision::Project(Box::new(projection))
        }
        "turn.completed" => {
            let turn = event
                .payload
                .get("turn")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let status = turn
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("failed");
            let mut projection = base();
            projection.event = "turn.completed";
            projection.payload = json!({
                "turn": {
                    "status": status,
                    "usage": turn.get("usage").cloned().unwrap_or_else(|| json!({})),
                    "effective_model": turn.get("effective_model").and_then(Value::as_str)
                        .unwrap_or(binding.model.as_str()),
                    "effective_provider": turn.get("effective_provider").and_then(Value::as_str)
                        .unwrap_or(binding.model_provider.as_str()),
                    "effective_billing_surface": turn.get("effective_billing_surface")
                        .and_then(Value::as_str).unwrap_or("provider_byok"),
                    "effective_billing_mode": turn.get("effective_billing_mode")
                        .and_then(Value::as_str).unwrap_or("local"),
                },
            });
            ProjectionDecision::Project(Box::new(projection))
        }
        _ => ProjectionDecision::Skip,
    }
}

pub(super) fn validate_existing_binding(
    binding: &RelayThreadBinding,
    command: &RuntimeChatPrompt,
    operation_fingerprint: &str,
    system_prompt_fingerprint: Option<&str>,
) -> Result<(), String> {
    if binding.model != command.model
        || binding.run_id != command.run_id
        || binding.model_provider != command.model_provider
        || binding.model_provider_id != command.model_provider_id
    {
        return Err("The Runtime Chat thread is pinned to a different provider route.".to_string());
    }
    if command.system_prompt.is_some()
        && (binding.first_operation_fingerprint != operation_fingerprint
            || binding.system_prompt_fingerprint.as_deref() != system_prompt_fingerprint)
    {
        return Err(
            "Runtime Chat system instructions are allowed only on the first turn.".to_string(),
        );
    }
    Ok(())
}

pub(super) fn resolve_interrupt_target(
    state: &RelayState,
    run_id: &str,
    scope: &RuntimeChatControlScope,
    virtual_turn_id: &str,
) -> Result<(String, String), String> {
    let binding = state
        .bindings
        .iter()
        .find(|binding| {
            binding.runtime_binding_id == scope.runtime_binding_id
                && binding.virtual_thread_id == scope.runtime_thread_id
        })
        .ok_or_else(|| "The Runtime Chat interrupt binding is unknown.".to_string())?;
    if binding.run_id != run_id {
        return Err("The Runtime Chat interrupt binding belongs to another run.".to_string());
    }
    let turn = binding
        .turns
        .get(virtual_turn_id)
        .ok_or_else(|| "The Runtime Chat interrupt turn is unknown.".to_string())?;
    Ok((
        binding.native_thread_id.clone(),
        turn.native_turn_id.clone(),
    ))
}

pub(super) fn validate_owner_component(value: &str, label: &str) -> Result<(), String> {
    if value.trim() != value || value.is_empty() || value.len() > 512 || value.contains('\0') {
        return Err(format!("The Runtime Chat {label} owner is invalid."));
    }
    Ok(())
}

pub(super) fn scoped_private_dir(root: &Path, target_ref: &str, session_id: &str) -> PathBuf {
    let mut hasher = Sha256::new();
    hasher.update(b"codewhale.runtime-chat-scope.v1\0");
    hasher.update(target_ref.as_bytes());
    hasher.update(b"\0");
    hasher.update(session_id.as_bytes());
    root.join(format!("scope-{}", hex_digest(hasher.finalize())))
}

pub(super) fn owner_scope_fingerprint(
    account_ref: &str,
    target_ref: &str,
    session_id: &str,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"codewhale.runtime-chat-owner.v1\0");
    hasher.update(account_ref.as_bytes());
    hasher.update(b"\0");
    hasher.update(target_ref.as_bytes());
    hasher.update(b"\0");
    hasher.update(session_id.as_bytes());
    hex_digest(hasher.finalize())
}

pub(super) fn bind_owner_scope(state: &mut RelayState, owner: &str) -> Result<(), String> {
    validate_fingerprint(owner)
        .map_err(|_| "The Runtime Chat account owner is invalid.".to_string())?;
    match state.owner_scope_fingerprint.as_deref() {
        Some(existing) if existing == owner => Ok(()),
        Some(_) => Err("This Runtime Chat session belongs to another account.".to_string()),
        None if state.bindings.is_empty() => {
            state.owner_scope_fingerprint = Some(owner.to_string());
            Ok(())
        }
        None => Err("The saved Runtime Chat state has no trusted account owner.".to_string()),
    }
}

pub(super) fn source_event_id(native_thread_id: &str, native_seq: u64) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"codewhale.runtime-chat-source-event.v1\0");
    hasher.update(native_thread_id.as_bytes());
    hasher.update(b"\0");
    hasher.update(native_seq.to_be_bytes());
    format!("native_event_{}", hex_digest(hasher.finalize()))
}

pub(super) fn reserved_native_turn_id(
    native_thread_id: &str,
    runtime_binding_id: &str,
    virtual_turn_id: &str,
    operation_fingerprint: &str,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"codewhale.runtime-chat-native-turn.v1\0");
    hasher.update(native_thread_id.as_bytes());
    hasher.update(b"\0");
    hasher.update(runtime_binding_id.as_bytes());
    hasher.update(b"\0");
    hasher.update(virtual_turn_id.as_bytes());
    hasher.update(b"\0");
    hasher.update(operation_fingerprint.as_bytes());
    format!("turn_{}", hex_digest(hasher.finalize()))
}

pub(super) fn hex_digest(digest: impl AsRef<[u8]>) -> String {
    digest
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub(super) struct ReconcilePageAccumulator {
    pub(super) matched_ids: Vec<(String, u64)>,
    pub(super) completed_turns: Vec<(u64, String)>,
    pub(super) scanned_pages: Vec<(u64, u64)>,
    pub(super) max_seq: u64,
}

impl ReconcilePageAccumulator {
    pub(super) fn new(projected_native_seq: u64) -> Self {
        Self {
            matched_ids: Vec::new(),
            completed_turns: Vec::new(),
            scanned_pages: Vec::new(),
            max_seq: projected_native_seq,
        }
    }

    pub(super) fn ingest_page(
        &mut self,
        binding: &RelayThreadBinding,
        page: &[RuntimeEventRecord],
        next_offset: u64,
        remaining_known: &mut HashSet<String>,
    ) {
        if let Some(last) = page.last() {
            self.scanned_pages.push((last.seq, next_offset));
        }
        for event in page {
            let id = source_event_id(&binding.native_thread_id, event.seq);
            if remaining_known.remove(&id) {
                self.matched_ids.push((id, event.seq));
                self.max_seq = self.max_seq.max(event.seq);
            }
            if event.seq > binding.projected_native_seq
                && let ProjectionDecision::Project(projection) =
                    project_native_event(binding, event)
                && projection.event == "turn.completed"
            {
                self.completed_turns
                    .push((event.seq, projection.virtual_turn_id));
            }
        }
    }
}

impl RuntimeChatRelayHost {
    fn other_run_unsettled_bindings(&self, target_run_id: &str) -> Vec<RelayThreadBinding> {
        self.state
            .lock()
            .bindings
            .iter()
            .filter(|b| {
                b.run_id != target_run_id && b.turns.values().any(|t| !t.terminal_projected)
            })
            .cloned()
            .collect()
    }

    fn finalize_reconciled_sources(
        &self,
        native_thread_id: &str,
        cursor: ThreadReadCursor,
        matched_ids: Vec<(String, u64)>,
        scanned_pages: Vec<(u64, u64)>,
        persisted_seq: u64,
    ) {
        let mut journaled = self.journaled_source_ids.lock();
        let mut repairs = self.pending_cursor_repairs.lock();
        for (id, seq) in &matched_ids {
            if *seq <= persisted_seq {
                journaled.remove(id);
                repairs.remove(id);
            }
        }
        drop(repairs);
        drop(journaled);
        let mut blocked = self.blocked_restored_sources.lock();
        for (id, seq) in matched_ids {
            if seq <= persisted_seq {
                blocked.remove(&id);
            }
        }
        drop(blocked);
        if let Some((_, covered_offset)) = scanned_pages
            .into_iter()
            .rfind(|(last_seq, _)| *last_seq <= persisted_seq)
        {
            let mut offsets = self.read_offsets.lock();
            let covered = ThreadReadCursor {
                epoch: cursor.epoch,
                offset: covered_offset,
            };
            let entry = offsets
                .entry(native_thread_id.to_string())
                .or_insert(covered);
            if entry.epoch == cursor.epoch && covered_offset > entry.offset {
                entry.offset = covered_offset;
            }
        }
    }

    fn flush_other_run_pending_repairs(&self, bindings: &[RelayThreadBinding]) {
        let thread_ids: HashSet<&str> = bindings
            .iter()
            .map(|b| b.native_thread_id.as_str())
            .collect();
        let repairs: Vec<(String, PendingCursorRepair)> = self
            .pending_cursor_repairs
            .lock()
            .iter()
            .filter(|(_, r)| thread_ids.contains(r.native_thread_id.as_str()))
            .map(|(id, r)| (id.clone(), r.clone()))
            .collect();
        for (source_id, repair) in repairs {
            let mut ok = true;
            for (seq, turn_id) in &repair.completed_turns {
                if self
                    .advance_projection_cursor(&repair.native_thread_id, *seq, Some(turn_id))
                    .is_err()
                {
                    ok = false;
                    break;
                }
            }
            if ok
                && self
                    .advance_projection_cursor(&repair.native_thread_id, repair.native_seq, None)
                    .is_ok()
            {
                self.pending_cursor_repairs.lock().remove(&source_id);
                self.blocked_restored_sources.lock().remove(&source_id);
                self.journaled_source_ids.lock().remove(&source_id);
            }
        }
    }

    pub(crate) async fn reconcile_other_run_journaled_terminals_async(&self, target_run_id: &str) {
        if self.journaled_source_ids.lock().is_empty() {
            return;
        }
        self.repair_pending_cursors_async().await;
        let mut remaining_known = self.journaled_source_ids.lock().clone();
        if remaining_known.is_empty() {
            return;
        }
        let bindings = self.other_run_unsettled_bindings(target_run_id);
        let store = self.manager.job_operation_store();
        for binding in bindings {
            if remaining_known.is_empty() {
                break;
            }
            let mut cursor = self
                .read_offsets
                .lock()
                .get(&binding.native_thread_id)
                .copied()
                .unwrap_or_default();
            let mut acc = ReconcilePageAccumulator::new(binding.projected_native_seq);
            loop {
                let store_clone = store.clone();
                let thread_id = binding.native_thread_id.clone();
                let offset = cursor.offset;
                let Ok(Ok((page, next_offset))) = tokio::task::spawn_blocking(move || {
                    store_clone.events_from_offset(
                        &thread_id,
                        offset,
                        Some(RELAY_OFFSET_SCAN_LIMIT),
                    )
                })
                .await
                else {
                    break;
                };
                if next_offset < cursor.offset {
                    cursor = ThreadReadCursor {
                        offset: 0,
                        epoch: cursor.epoch.saturating_add(1),
                    };
                    self.read_offsets
                        .lock()
                        .insert(binding.native_thread_id.clone(), cursor);
                    acc = ReconcilePageAccumulator::new(binding.projected_native_seq);
                    continue;
                }
                if page.is_empty() || next_offset == cursor.offset {
                    break;
                }
                acc.ingest_page(&binding, &page, next_offset, &mut remaining_known);
                cursor.offset = next_offset;
                if page.len() < RELAY_OFFSET_SCAN_LIMIT || remaining_known.is_empty() {
                    break;
                }
                tokio::task::yield_now().await;
            }
            if acc.matched_ids.is_empty() {
                continue;
            }
            let mut persisted_seq = binding.projected_native_seq;
            let mut failed = false;
            for (seq, turn_id) in acc
                .completed_turns
                .into_iter()
                .filter(|(seq, _)| *seq <= acc.max_seq)
            {
                if self
                    .advance_projection_cursor_async(&binding.native_thread_id, seq, Some(&turn_id))
                    .await
                    .is_ok()
                {
                    persisted_seq = persisted_seq.max(seq);
                } else {
                    failed = true;
                    break;
                }
            }
            if !failed
                && acc.max_seq > persisted_seq
                && self
                    .advance_projection_cursor_async(&binding.native_thread_id, acc.max_seq, None)
                    .await
                    .is_ok()
            {
                persisted_seq = acc.max_seq;
            }
            self.finalize_reconciled_sources(
                &binding.native_thread_id,
                cursor,
                acc.matched_ids,
                acc.scanned_pages,
                persisted_seq,
            );
        }
    }

    pub(super) fn reconcile_other_run_journaled_terminals(&self, target_run_id: &str) {
        const MAX_SYNC_RECOVERY_PAGES_TOTAL: usize = 4;
        let bindings = self.other_run_unsettled_bindings(target_run_id);
        if bindings.is_empty() {
            return;
        }
        self.flush_other_run_pending_repairs(&bindings);
        let mut remaining_known = self.journaled_source_ids.lock().clone();
        if remaining_known.is_empty() {
            return;
        }
        let store = self.manager.job_operation_store();
        let mut remaining_pages = MAX_SYNC_RECOVERY_PAGES_TOTAL;
        for binding in bindings {
            if remaining_known.is_empty() || remaining_pages == 0 {
                break;
            }
            let mut cursor = self
                .read_offsets
                .lock()
                .get(&binding.native_thread_id)
                .copied()
                .unwrap_or_default();
            let mut acc = ReconcilePageAccumulator::new(binding.projected_native_seq);
            while remaining_pages > 0 {
                remaining_pages -= 1;
                let Ok((page, next_offset)) = store.events_from_offset(
                    &binding.native_thread_id,
                    cursor.offset,
                    Some(RELAY_OFFSET_SCAN_LIMIT),
                ) else {
                    break;
                };
                if next_offset < cursor.offset {
                    cursor = ThreadReadCursor {
                        offset: 0,
                        epoch: cursor.epoch.saturating_add(1),
                    };
                    self.read_offsets
                        .lock()
                        .insert(binding.native_thread_id.clone(), cursor);
                    acc = ReconcilePageAccumulator::new(binding.projected_native_seq);
                    continue;
                }
                if page.is_empty() || next_offset == cursor.offset {
                    break;
                }
                acc.ingest_page(&binding, &page, next_offset, &mut remaining_known);
                cursor.offset = next_offset;
                if page.len() < RELAY_OFFSET_SCAN_LIMIT || remaining_known.is_empty() {
                    break;
                }
            }
            if acc.matched_ids.is_empty() {
                continue;
            }
            let mut persisted_seq = binding.projected_native_seq;
            let mut failed = false;
            for (seq, turn_id) in acc
                .completed_turns
                .into_iter()
                .filter(|(seq, _)| *seq <= acc.max_seq)
            {
                if self
                    .advance_projection_cursor(&binding.native_thread_id, seq, Some(&turn_id))
                    .is_ok()
                {
                    persisted_seq = persisted_seq.max(seq);
                } else {
                    failed = true;
                    break;
                }
            }
            if !failed
                && acc.max_seq > persisted_seq
                && self
                    .advance_projection_cursor(&binding.native_thread_id, acc.max_seq, None)
                    .is_ok()
            {
                persisted_seq = acc.max_seq;
            }
            self.finalize_reconciled_sources(
                &binding.native_thread_id,
                cursor,
                acc.matched_ids,
                acc.scanned_pages,
                persisted_seq,
            );
        }
    }
}

pub(super) fn canonical_json_value(value: &Value) -> Value {
    match value {
        Value::Array(values) => Value::Array(values.iter().map(canonical_json_value).collect()),
        Value::Object(values) => {
            let mut keys = values.keys().collect::<Vec<_>>();
            keys.sort_unstable();
            let mut canonical = serde_json::Map::new();
            for key in keys {
                canonical.insert(key.clone(), canonical_json_value(&values[key]));
            }
            Value::Object(canonical)
        }
        _ => value.clone(),
    }
}
