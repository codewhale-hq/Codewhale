use super::*;

pub(super) fn read_complete_event(
    reader: &mut impl BufRead,
    path: &Path,
) -> Result<Option<RuntimeEventRecord>> {
    Ok(read_complete_event_bytes(reader, path)?.map(|(event, _)| event))
}

pub(super) fn read_complete_event_bytes(
    reader: &mut impl BufRead,
    path: &Path,
) -> Result<Option<(RuntimeEventRecord, u64)>> {
    let mut skipped = 0u64;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        // A concurrent append can be visible before write_all finishes. The
        // subscribed broadcast path will deliver that event after its durable
        // append completes, so stop at an unterminated live tail instead of
        // misclassifying it as durable corruption. Store startup separately
        // truncates an unterminated tail left by a dead process.
        if !line.ends_with('\n') {
            return Ok(None);
        }
        skipped += u64::try_from(line.len()).unwrap_or(u64::MAX);
        if line.trim().is_empty() {
            continue;
        }
        let event = serde_json::from_str(&line)
            .with_context(|| format!("Failed to parse event line in {}", path.display()))?;
        return Ok(Some((event, skipped)));
    }
}

/// Remove only an unterminated final JSONL fragment left by a process or
/// machine stopping before the append's newline commit marker. This includes
/// an otherwise valid JSON object whose delimiter never reached disk: without
/// the newline, the append did not commit. A newline-terminated bad record is
/// not crash debris we can identify safely, so normal replay keeps rejecting
/// it instead of silently discarding durable data.
pub(super) fn repair_torn_event_log_tails(events_dir: &Path) -> Result<()> {
    let events_dir = checked_existing_runtime_store_dir(events_dir)?;
    for entry in fs::read_dir(&events_dir)
        .with_context(|| format!("Failed to read {}", events_dir.display()))?
    {
        let entry = entry?;
        let path = entry.path();
        if path
            .extension()
            .is_none_or(|extension| extension != "jsonl")
        {
            continue;
        }
        if !entry
            .file_type()
            .with_context(|| format!("Failed to inspect {}", path.display()))?
            .is_file()
        {
            continue;
        }
        repair_torn_event_log_tail(&path)?;
    }
    Ok(())
}

pub(super) fn repair_torn_event_log_tail(path: &Path) -> Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let mut file = open_runtime_store_file(path, "Runtime event tail recovery", |options| {
        options.read(true).write(true);
    })?;
    let len = file
        .metadata()
        .with_context(|| format!("Failed to inspect {}", path.display()))?
        .len();
    if len == 0 {
        return Ok(());
    }

    file.seek(SeekFrom::End(-1))?;
    let mut last = [0_u8; 1];
    file.read_exact(&mut last)?;
    if last[0] == b'\n' {
        return Ok(());
    }

    let mut search_end = len;
    let mut truncate_at = 0_u64;
    let mut buffer = [0_u8; 8 * 1024];
    let buffer_len = u64::try_from(buffer.len()).expect("event recovery buffer fits u64");
    while search_end > 0 {
        let chunk_len = usize::try_from(search_end.min(buffer_len))
            .expect("event recovery chunk length fits usize");
        let chunk_len_u64 = u64::try_from(chunk_len).expect("event recovery chunk length fits u64");
        let chunk_start = search_end - chunk_len_u64;
        file.seek(SeekFrom::Start(chunk_start))?;
        file.read_exact(&mut buffer[..chunk_len])?;
        if let Some(index) = buffer[..chunk_len].iter().rposition(|byte| *byte == b'\n') {
            truncate_at = chunk_start
                + u64::try_from(index).expect("event recovery newline index fits u64")
                + 1;
            break;
        }
        search_end = chunk_start;
    }

    file.set_len(truncate_at)
        .with_context(|| format!("Failed to truncate torn tail in {}", path.display()))?;
    file.sync_all()
        .with_context(|| format!("Failed to sync repaired {}", path.display()))?;
    tracing::warn!(
        path = %path.display(),
        removed_bytes = len.saturating_sub(truncate_at),
        "Recovered an unterminated Runtime event-log tail"
    );
    Ok(())
}
