use super::*;

impl RuntimeThreadStore {
    /// The thread's event log and its committed length.
    pub(super) fn open_event_log(&self, thread_id: &str) -> Result<Option<(File, u64)>> {
        let path = self.events_path(thread_id)?;
        self.with_event_transaction(EVENT_TRANSACTION_LOCK_TIMEOUT, || {
            reject_symlinked_store_dir(&self.events_dir)?;
            if !path.exists() {
                return Ok(None);
            }
            let file = open_runtime_store_file(&path, "Runtime event replay", |options| {
                options.read(true);
            })?;
            let committed_len = file
                .metadata()
                .with_context(|| format!("Failed to inspect {}", path.display()))?
                .len();
            Ok(Some((file, committed_len)))
        })
    }

    /// Like [`Self::open_event_reader`], but without the history a client that
    /// has seen `since_seq` already holds. A few events up to `since_seq` can
    /// still come first.
    ///
    /// Every event is numbered and appended under the store's event lock, so
    /// sequence numbers rise in file order and the end of the log is enough.
    pub(super) fn open_event_reader_after(
        &self,
        thread_id: &str,
        since_seq: Option<u64>,
    ) -> Result<Option<RuntimeEventReader>> {
        let Some((mut file, committed_len)) = self.open_event_log(thread_id)? else {
            return Ok(None);
        };
        let mut offset = 0;
        if let Some(since) = since_seq {
            let path = self.events_path(thread_id)?;
            offset = Self::find_from_log_end(&mut file, committed_len, |reader, offset| {
                if offset == 0 {
                    return Ok(Some(0));
                }
                let first = read_complete_event(reader, &path)?;
                Ok(first.filter(|event| event.seq <= since).map(|_| offset))
            })?;
        }
        file.seek(SeekFrom::Start(offset))?;
        Ok(Some(BufReader::new(file.take(committed_len - offset))))
    }

    /// Read ever larger windows at the end of an event log until `read`
    /// answers. It gets a reader at the start of a line and that line's
    /// offset. The last window is the whole log, at offset 0, where `read`
    /// must answer.
    pub(super) fn find_from_log_end<T>(
        file: &mut File,
        committed_len: u64,
        mut read: impl FnMut(&mut BufReader<std::io::Take<&mut File>>, u64) -> Result<Option<T>>,
    ) -> Result<T> {
        let mut window = EVENT_LOG_TAIL_WINDOW;
        loop {
            let mut offset = committed_len.saturating_sub(window);
            if offset > 0 {
                // Move on to the next line. Starting one byte early keeps a
                // line that begins exactly at the window.
                offset -= 1;
                file.seek(SeekFrom::Start(offset))?;
                let mut reader = BufReader::new((&mut *file).take(committed_len - offset));
                offset += u64::try_from(reader.skip_until(b'\n')?).unwrap_or(u64::MAX);
            }
            file.seek(SeekFrom::Start(offset))?;
            let mut reader = BufReader::new((&mut *file).take(committed_len - offset));
            if let Some(answer) = read(&mut reader, offset)? {
                return Ok(answer);
            }
            anyhow::ensure!(offset > 0, "Runtime event log search gave no answer");
            window = window.saturating_mul(4);
        }
    }

    /// Whether the log holds the turn's completion. It can only follow the
    /// turn's creation, so the log is read back to there. A log that never
    /// recorded the turn's start is read in full.
    pub(super) fn contains_turn_completed(
        &self,
        thread_id: &str,
        turn_id: &str,
        turn_created_at: Option<DateTime<Utc>>,
    ) -> Result<bool> {
        let Some((mut file, committed_len)) = self.open_event_log(thread_id)? else {
            return Ok(false);
        };
        let path = self.events_path(thread_id)?;
        let Some(created_at) = turn_created_at else {
            let mut reader = BufReader::new(file.take(committed_len));
            while let Some(event) = read_complete_event(&mut reader, &path)? {
                if event.turn_id.as_deref() == Some(turn_id) && event.event == "turn.completed" {
                    return Ok(true);
                }
            }
            return Ok(false);
        };
        Self::find_from_log_end(&mut file, committed_len, |reader, offset| {
            let mut reaches_past_creation = None;
            let mut started = false;
            while let Some(event) = read_complete_event(reader, &path)? {
                reaches_past_creation.get_or_insert(event.timestamp < created_at);
                if event.turn_id.as_deref() != Some(turn_id) {
                    continue;
                }
                match event.event.as_str() {
                    "turn.completed" => return Ok(Some(true)),
                    "turn.started" => started = true,
                    _ => {}
                }
            }
            let complete = offset == 0 || (started && reaches_past_creation == Some(true));
            Ok(complete.then_some(false))
        })
    }
}
