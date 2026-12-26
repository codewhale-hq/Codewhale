use std::collections::VecDeque;
use std::io::{BufRead, Read, Seek, SeekFrom};

use anyhow::{Context, Result};
use codewhale_protocol::fleet::{FleetEventReplay, FleetRunId, FleetRuntimeEvent};

use super::{
    FleetEventReplayError, FleetLedger, FleetLedgerRecord, FleetLedgerState, apply_record,
    runtime_events_from_record,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LedgerFileIdentity {
    #[cfg(unix)]
    Unix { dev: u64, ino: u64 },
    #[cfg(windows)]
    Windows { volume: u32, index: u64 },
}

fn ledger_file_identity(file: &std::fs::File) -> std::io::Result<LedgerFileIdentity> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let meta = file.metadata()?;
        Ok(LedgerFileIdentity::Unix {
            dev: meta.dev(),
            ino: meta.ino(),
        })
    }
    #[cfg(windows)]
    {
        let id = codewhale_util::path_identity::windows_file_identity(file)?;
        Ok(LedgerFileIdentity::Windows {
            volume: id.volume,
            index: id.index,
        })
    }
    #[cfg(all(not(unix), not(windows)))]
    {
        let _ = file;
        unreachable!()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FirstRecordFingerprint {
    end_offset: u64,
    sha256_hex: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReadLinesOutcome {
    Completed,
    EpochChanged,
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FleetReplayTailStats {
    pub last_bytes_read: u64,
    pub last_tail_bytes_read: u64,
    pub total_bytes_read: u64,
    pub full_rebuilds: usize,
}

#[derive(Debug, Clone)]
pub struct FleetEventReplayTail {
    initialized: bool,
    run_id: Option<FleetRunId>,
    file_identity: Option<LedgerFileIdentity>,
    first_record: Option<FirstRecordFingerprint>,
    byte_offset: u64,
    line_no: usize,
    replay_epoch: String,
    history_compacted: bool,
    dropped_prefix: bool,
    run_exists: bool,
    state: FleetLedgerState,
    anchor_cursor: Option<String>,
    buffered_events: VecDeque<FleetRuntimeEvent>,
    #[cfg(any(test, feature = "test-support"))]
    stats: FleetReplayTailStats,
}

impl Default for FleetEventReplayTail {
    fn default() -> Self {
        Self {
            initialized: false,
            run_id: None,
            file_identity: None,
            first_record: None,
            byte_offset: 0,
            line_no: 0,
            replay_epoch: "legacy".to_string(),
            history_compacted: false,
            dropped_prefix: false,
            run_exists: false,
            state: FleetLedgerState::default(),
            anchor_cursor: None,
            buffered_events: VecDeque::new(),
            #[cfg(any(test, feature = "test-support"))]
            stats: FleetReplayTailStats::default(),
        }
    }
}

impl FleetEventReplayTail {
    fn reset_for_full_scan(&mut self, run_id: &FleetRunId, identity: LedgerFileIdentity) {
        self.initialized = true;
        self.run_id = Some(run_id.clone());
        self.file_identity = Some(identity);
        self.first_record = None;
        self.byte_offset = 0;
        self.line_no = 0;
        self.replay_epoch.clear();
        self.replay_epoch.push_str("legacy");
        self.history_compacted = false;
        self.dropped_prefix = false;
        self.run_exists = false;
        self.state = FleetLedgerState::default();
        self.anchor_cursor = None;
        self.buffered_events.clear();
    }

    fn reset_missing(&mut self) {
        self.initialized = false;
        self.run_id = None;
        self.file_identity = None;
        self.first_record = None;
        self.byte_offset = 0;
        self.line_no = 0;
        self.replay_epoch.clear();
        self.replay_epoch.push_str("legacy");
        self.history_compacted = false;
        self.dropped_prefix = false;
        self.run_exists = false;
        self.state = FleetLedgerState::default();
        self.anchor_cursor = None;
        self.buffered_events.clear();
    }

    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn stats(&self) -> FleetReplayTailStats {
        self.stats
    }

    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn byte_offset(&self) -> u64 {
        self.byte_offset
    }

    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn line_no(&self) -> usize {
        self.line_no
    }
}

impl FleetLedger {
    /// Read one bounded page from the durable Fleet transition history.
    ///
    /// A cursor is the opaque digest of a ledger transition, not a global
    /// worker sequence. That distinction matters because worker `seq` values
    /// restart for each `(worker, task)` lifecycle. Recent cursors survive a
    /// process restart and normal appends. Ledger compaction may intentionally
    /// discard old history; in that case callers receive `CursorUnavailable`
    /// and must reload the current run projection instead of silently skipping
    /// an unknown gap.
    pub fn replay_events(
        &self,
        run_id: &FleetRunId,
        after: Option<&str>,
        limit: usize,
    ) -> std::result::Result<FleetEventReplay, FleetEventReplayError> {
        let mut tail = FleetEventReplayTail::default();
        self.replay_events_incremental(&mut tail, run_id, after, limit)
    }

    /// Read one bounded page while reusing per-stream offset, line number,
    /// replay epoch, and reconstructed state across live polls.
    pub fn replay_events_incremental(
        &self,
        tail: &mut FleetEventReplayTail,
        run_id: &FleetRunId,
        after: Option<&str>,
        limit: usize,
    ) -> std::result::Result<FleetEventReplay, FleetEventReplayError> {
        self.with_read_lock(|| {
            Ok(self.replay_events_incremental_unlocked(tail, run_id, after, limit))
        })
        .map_err(|error| FleetEventReplayError::Storage {
            message: error.to_string(),
        })?
    }

    fn replay_events_incremental_unlocked(
        &self,
        tail: &mut FleetEventReplayTail,
        run_id: &FleetRunId,
        after: Option<&str>,
        limit: usize,
    ) -> std::result::Result<FleetEventReplay, FleetEventReplayError> {
        let mut file = match self.ledger_file.open_file_shared() {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                tail.reset_missing();
                return Err(FleetEventReplayError::UnknownRun {
                    run_id: run_id.0.clone(),
                });
            }
            Err(error) => {
                return Err(FleetEventReplayError::Storage {
                    message: format!("Opening Fleet ledger for replay: {error}"),
                });
            }
        };

        let file_len = file
            .metadata()
            .context("Reading Fleet ledger metadata for replay")
            .map_err(storage_err)?
            .len();
        let identity = ledger_file_identity(&file)
            .context("Reading Fleet ledger identity for replay")
            .map_err(storage_err)?;

        let tracking_same_run = tail.initialized && tail.run_id.as_ref() == Some(run_id);
        let mut total_read = 0_u64;
        let mut tail_read = 0_u64;
        let mut did_full_scan = false;
        let mut history_replaced = false;

        let can_try_incremental = tracking_same_run
            && tail.file_identity == Some(identity)
            && tail.byte_offset > 0
            && file_len >= tail.byte_offset
            && tail.first_record.is_some();

        let mut need_full_scan = !can_try_incremental;
        if tracking_same_run
            && (tail.file_identity != Some(identity) || file_len < tail.byte_offset)
        {
            history_replaced = true;
        }

        if !need_full_scan {
            let first_matches = verify_first_record(
                &mut file,
                tail.first_record.as_ref().expect("checked above"),
                &mut total_read,
            )
            .map_err(storage_err)?;
            if !first_matches {
                need_full_scan = true;
                history_replaced = true;
            }
        }

        if !need_full_scan && file_len > tail.byte_offset {
            file.seek(SeekFrom::Start(tail.byte_offset))
                .context("Seeking Fleet ledger replay tail")
                .map_err(storage_err)?;
            let mut reader = std::io::BufReader::new(&mut file);
            let outcome = read_complete_lines(&mut reader, run_id, tail, true, &mut tail_read)
                .map_err(storage_err)?;
            total_read = total_read.saturating_add(tail_read);
            if outcome == ReadLinesOutcome::EpochChanged {
                need_full_scan = true;
                history_replaced = true;
            } else {
                tail.run_exists = tail.state.runs.contains_key(&run_id.0);
            }
        }

        if need_full_scan {
            run_full_scan(
                &mut file,
                identity,
                run_id,
                tail,
                &mut total_read,
                &mut tail_read,
            )
            .map_err(storage_err)?;
            did_full_scan = true;
        }

        #[cfg(any(test, feature = "test-support"))]
        {
            tail.stats.last_bytes_read = total_read;
            tail.stats.last_tail_bytes_read = tail_read;
            tail.stats.total_bytes_read = tail.stats.total_bytes_read.saturating_add(total_read);
            if did_full_scan {
                tail.stats.full_rebuilds = tail.stats.full_rebuilds.saturating_add(1);
            }
        }

        if !tail.run_exists {
            return Err(FleetEventReplayError::UnknownRun {
                run_id: run_id.0.clone(),
            });
        }
        if history_replaced && after.is_some() {
            return Err(FleetEventReplayError::CursorUnavailable {
                run_id: run_id.0.clone(),
            });
        }

        let limit = limit.clamp(1, 1_000);
        if let Some(after) = after {
            let normalized = after.replacen("_tail-", "_tail_", 1);
            if let Some(page) = slice_after_buffered(tail, run_id, &normalized, limit) {
                return Ok(page);
            }
            if !did_full_scan {
                let mut fallback_total = 0_u64;
                let mut fallback_tail = 0_u64;
                run_full_scan(
                    &mut file,
                    identity,
                    run_id,
                    tail,
                    &mut fallback_total,
                    &mut fallback_tail,
                )
                .map_err(storage_err)?;
                #[cfg(any(test, feature = "test-support"))]
                {
                    tail.stats.last_bytes_read =
                        tail.stats.last_bytes_read.saturating_add(fallback_total);
                    tail.stats.last_tail_bytes_read = fallback_tail;
                    tail.stats.total_bytes_read =
                        tail.stats.total_bytes_read.saturating_add(fallback_total);
                    tail.stats.full_rebuilds = tail.stats.full_rebuilds.saturating_add(1);
                }
                if !tail.run_exists {
                    return Err(FleetEventReplayError::UnknownRun {
                        run_id: run_id.0.clone(),
                    });
                }
                if let Some(page) = slice_after_buffered(tail, run_id, &normalized, limit) {
                    return Ok(page);
                }
            }
            return Err(FleetEventReplayError::CursorUnavailable {
                run_id: run_id.0.clone(),
            });
        }

        let start = tail.buffered_events.len().saturating_sub(limit);
        if start > 0 {
            tail.buffered_events.drain(..start);
            tail.dropped_prefix = true;
            tail.anchor_cursor = None;
        }
        let events: Vec<_> = tail.buffered_events.iter().cloned().collect();
        let history_truncated = start > 0 || tail.dropped_prefix || tail.history_compacted;
        let next_cursor = events.last().map(|event| event.cursor.clone());
        Ok(FleetEventReplay {
            run_id: run_id.clone(),
            events,
            has_more: false,
            history_truncated,
            next_cursor,
        })
    }
}

fn storage_err(error: anyhow::Error) -> FleetEventReplayError {
    FleetEventReplayError::Storage {
        message: error.to_string(),
    }
}

fn verify_first_record(
    file: &mut std::fs::File,
    expected: &FirstRecordFingerprint,
    bytes_read: &mut u64,
) -> Result<bool> {
    let prefix_len = usize::try_from(expected.end_offset)
        .context("Fleet ledger first record exceeds addressable memory")?;
    file.seek(SeekFrom::Start(0))
        .context("Seeking Fleet ledger start for first-record verification")?;
    let mut prefix = vec![0_u8; prefix_len];
    file.read_exact(&mut prefix)
        .context("Reading Fleet ledger first record for verification")?;
    *bytes_read = bytes_read.saturating_add(expected.end_offset);
    Ok(codewhale_runtime::hashing::sha256_hex(&prefix) == expected.sha256_hex)
}

fn run_full_scan(
    file: &mut std::fs::File,
    identity: LedgerFileIdentity,
    run_id: &FleetRunId,
    tail: &mut FleetEventReplayTail,
    total_read: &mut u64,
    tail_read: &mut u64,
) -> Result<()> {
    file.seek(SeekFrom::Start(0))
        .context("Seeking Fleet ledger start for full replay")?;
    tail.reset_for_full_scan(run_id, identity);
    let mut reader = std::io::BufReader::new(file);
    let mut full_bytes = 0_u64;
    let _outcome = read_complete_lines(&mut reader, run_id, tail, false, &mut full_bytes)?;
    *total_read = total_read.saturating_add(full_bytes);
    *tail_read = full_bytes;
    tail.run_exists = tail.state.runs.contains_key(&run_id.0);
    Ok(())
}

fn slice_after_buffered(
    tail: &mut FleetEventReplayTail,
    run_id: &FleetRunId,
    normalized_after: &str,
    limit: usize,
) -> Option<FleetEventReplay> {
    if tail.anchor_cursor.as_deref() != Some(normalized_after) {
        let position = tail
            .buffered_events
            .iter()
            .position(|event| event.cursor == normalized_after)?;
        tail.buffered_events.drain(..=position);
        tail.anchor_cursor = Some(normalized_after.to_string());
    }
    let has_more = tail.buffered_events.len() > limit;
    let events: Vec<_> = tail.buffered_events.iter().take(limit).cloned().collect();
    let next_cursor = events.last().map(|event| event.cursor.clone());
    Some(FleetEventReplay {
        run_id: run_id.clone(),
        events,
        has_more,
        history_truncated: false,
        next_cursor,
    })
}

fn strip_line_ending(raw: &[u8]) -> &[u8] {
    let stripped = raw.strip_suffix(b"\n").unwrap_or(raw);
    stripped.strip_suffix(b"\r").unwrap_or(stripped)
}

fn read_complete_lines(
    reader: &mut std::io::BufReader<&mut std::fs::File>,
    run_filter: &FleetRunId,
    tail: &mut FleetEventReplayTail,
    is_incremental: bool,
    bytes_read: &mut u64,
) -> Result<ReadLinesOutcome> {
    let mut raw = Vec::new();
    let mut prefix_buf = if tail.first_record.is_none() && tail.byte_offset == 0 {
        Some(Vec::new())
    } else {
        None
    };

    loop {
        raw.clear();
        let count = reader
            .read_until(b'\n', &mut raw)
            .context("Reading Fleet ledger line during event replay")?;
        *bytes_read = bytes_read.saturating_add(count as u64);
        if count == 0 {
            return Ok(ReadLinesOutcome::Completed);
        }
        if !raw.ends_with(b"\n") {
            return Ok(ReadLinesOutcome::Completed);
        }

        let current_line_no = tail.line_no;
        tail.byte_offset = tail.byte_offset.saturating_add(count as u64);
        tail.line_no = tail.line_no.saturating_add(1);

        if let Some(prefix) = prefix_buf.as_mut() {
            prefix.extend_from_slice(&raw);
            if !raw.iter().all(u8::is_ascii_whitespace) {
                tail.first_record = Some(FirstRecordFingerprint {
                    end_offset: tail.byte_offset,
                    sha256_hex: codewhale_runtime::hashing::sha256_hex(prefix),
                });
                prefix_buf = None;
            }
        }

        let trimmed = strip_line_ending(&raw);
        let line = match std::str::from_utf8(trimmed) {
            Ok(line) => line,
            Err(error) => {
                tracing::warn!(
                    "fleet ledger line {} unreadable during event replay: {}",
                    current_line_no + 1,
                    error
                );
                continue;
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        let record = match serde_json::from_str::<FleetLedgerRecord>(line) {
            Ok(record) => record,
            Err(error) => {
                tracing::warn!(
                    "fleet ledger line {} parse error during event replay (skipping): {}",
                    current_line_no + 1,
                    error
                );
                continue;
            }
        };
        if let FleetLedgerRecord::ReplayEpoch { epoch } = &record {
            if is_incremental {
                return Ok(ReadLinesOutcome::EpochChanged);
            }
            tail.replay_epoch.clone_from(epoch);
            tail.history_compacted = true;
            apply_record(&mut tail.state, record);
            continue;
        }
        for event in
            runtime_events_from_record(&record, &tail.state, current_line_no, &tail.replay_epoch)
        {
            if event.run_id == *run_filter {
                tail.buffered_events.push_back(event);
            }
        }
        apply_record(&mut tail.state, record);
    }
}
