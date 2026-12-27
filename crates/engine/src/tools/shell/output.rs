use std::collections::VecDeque;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use encoding_rs::{CoderResult, Decoder, Encoding, UTF_8};

const BOUNDED_OUTPUT_MAX_LINES: usize = 400;
const BOUNDED_OUTPUT_MAX_BYTES: usize = 16 * 1024;
const BOUNDED_OUTPUT_RETAIN_BYTES: usize = BOUNDED_OUTPUT_MAX_BYTES + 4;

#[derive(Debug, Clone)]
pub(super) struct SessionArtifactSpec {
    pub(super) session_id: String,
    pub(super) artifact_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PersistedShellArtifact {
    pub(super) artifact_id: String,
    pub(super) session_id: String,
    pub(super) absolute_path: PathBuf,
    pub(super) relative_path: PathBuf,
    pub(super) byte_size: u64,
    pub(super) complete: bool,
    pub(super) digest: String,
}

pub(super) fn persist_shell_output_artifact(
    session_id: &str,
    origin_tool_call_id: Option<&str>,
    fallback_key: &str,
    raw_bytes: &[u8],
) -> io::Result<PersistedShellArtifact> {
    if !codewhale_runtime::artifacts::is_valid_session_id(session_id) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "session artifact storage is unavailable without a valid session id",
        ));
    }
    let raw_id = origin_tool_call_id
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .unwrap_or(fallback_key);
    let artifact_id = codewhale_runtime::artifacts::artifact_id_for_tool_call(raw_id);
    persist_shell_bytes_with_spec(
        &SessionArtifactSpec {
            session_id: session_id.to_string(),
            artifact_id,
        },
        raw_bytes,
    )
}

fn persist_shell_bytes_with_spec(
    spec: &SessionArtifactSpec,
    raw_bytes: &[u8],
) -> io::Result<PersistedShellArtifact> {
    let (absolute_path, relative_path) =
        codewhale_runtime::artifacts::write_session_artifact_immutable(
            &spec.session_id,
            &spec.artifact_id,
            raw_bytes,
        )?;
    let digest = codewhale_runtime::hashing::sha256_hex(raw_bytes);
    Ok(PersistedShellArtifact {
        artifact_id: spec.artifact_id.clone(),
        session_id: spec.session_id.clone(),
        complete: true,
        absolute_path,
        relative_path,
        byte_size: raw_bytes.len().try_into().unwrap_or(u64::MAX),
        digest,
    })
}

#[derive(Debug)]
pub(super) struct BoundedOutputSnapshot {
    pub(super) content: String,
    pub(super) total_bytes: usize,
    pub(super) retained_bytes: usize,
    pub(super) truncated: bool,
    pub(super) persisted_artifact: Option<PersistedShellArtifact>,
}

pub(super) struct BoundedOutputAccumulator {
    tail: VecDeque<u8>,
    tail_newlines: usize,
    total_bytes: usize,
    total_newlines: usize,
    current_line_bytes: usize,
    last_line_bytes: usize,
    front_clipped: bool,
    last_byte: Option<u8>,
    decoder: Decoder,
    stream_finished: bool,
    stream_error: Option<String>,
    temp: Option<tempfile::NamedTempFile>,
    session_artifact: Option<SessionArtifactSpec>,
    persisted_artifact: Option<PersistedShellArtifact>,
    spill_unavailable: Option<String>,
}

impl BoundedOutputAccumulator {
    pub(super) fn new_in(
        spill_dir: Option<&Path>,
        session_artifact: Option<SessionArtifactSpec>,
    ) -> Self {
        let mut builder = tempfile::Builder::new();
        builder.prefix("codewhale-bash-");
        let temp = match spill_dir {
            Some(dir) => builder.tempfile_in(dir),
            None => builder.tempfile(),
        };
        let (temp, spill_unavailable) = match temp {
            Ok(temp) => (Some(temp), None),
            Err(error) => {
                tracing::warn!(
                    error = %error,
                    "shell output spill file unavailable; continuing with the in-memory tail only"
                );
                (None, Some(spill_unavailable_reason(&error)))
            }
        };
        Self {
            tail: VecDeque::with_capacity(BOUNDED_OUTPUT_RETAIN_BYTES),
            tail_newlines: 0,
            total_bytes: 0,
            total_newlines: 0,
            current_line_bytes: 0,
            last_line_bytes: 0,
            front_clipped: false,
            last_byte: None,
            decoder: UTF_8.new_decoder_without_bom_handling(),
            stream_finished: false,
            stream_error: None,
            temp,
            session_artifact,
            persisted_artifact: None,
            spill_unavailable,
        }
    }

    /// Why the complete output is not being persisted, if it is not.
    #[cfg(test)]
    pub(super) fn spill_unavailable(&self) -> Option<&str> {
        self.spill_unavailable.as_deref()
    }

    fn decode(&mut self, bytes: &[u8], last: bool) -> String {
        let capacity = self
            .decoder
            .max_utf8_buffer_length(bytes.len())
            .unwrap_or(bytes.len().saturating_mul(3).saturating_add(3));
        let mut decoded = String::with_capacity(capacity);
        let mut offset = 0;
        loop {
            let (result, read, _) =
                self.decoder
                    .decode_to_string(&bytes[offset..], &mut decoded, last);
            offset += read;
            if result == CoderResult::InputEmpty {
                return decoded;
            }
            decoded.reserve(capacity.max(4));
        }
    }

    pub(super) fn append(&mut self, raw: &[u8]) -> io::Result<()> {
        if self.stream_finished {
            return Err(io::Error::other(
                "shell output arrived after the stream closed",
            ));
        }
        if let Some(temp) = self.temp.as_mut() {
            temp.write_all(raw)?;
        }
        let decoded = self.decode(raw, false);
        self.append_decoded(decoded.as_bytes());
        Ok(())
    }

    pub(super) fn finish(&mut self) -> io::Result<()> {
        if !self.stream_finished {
            let decoded = self.decode(&[], true);
            self.append_decoded(decoded.as_bytes());
            if let Some(temp) = self.temp.as_mut() {
                temp.flush()?;
            }
            self.stream_finished = true;
        }
        Ok(())
    }

    /// Add a sentence from Codewhale itself after the command's own output.
    fn append_notice(&mut self, notice: &str) {
        if let Some(temp) = self.temp.as_mut()
            && let Err(error) = temp.write_all(notice.as_bytes())
        {
            self.stream_error = Some(error.to_string());
        }
        self.append_decoded(notice.as_bytes());
    }

    pub(super) fn record_error(&mut self, error: &io::Error) {
        self.stream_error = Some(error.to_string());
    }

    fn append_decoded(&mut self, bytes: &[u8]) {
        self.total_bytes = self.total_bytes.saturating_add(bytes.len());
        for &byte in bytes {
            self.tail.push_back(byte);
            if byte == b'\n' {
                self.tail_newlines += 1;
                self.total_newlines += 1;
                self.last_line_bytes = self.current_line_bytes;
                self.current_line_bytes = 0;
            } else {
                self.current_line_bytes += 1;
            }
            self.last_byte = Some(byte);
        }
        while self.tail.len() > BOUNDED_OUTPUT_RETAIN_BYTES {
            self.pop_front();
            self.front_clipped = true;
        }
        while self.tail_lines() > BOUNDED_OUTPUT_MAX_LINES {
            while let Some(byte) = self.tail.pop_front() {
                if byte == b'\n' {
                    self.tail_newlines -= 1;
                    break;
                }
            }
            self.front_clipped = false;
        }
    }

    fn pop_front(&mut self) {
        if self.tail.pop_front() == Some(b'\n') {
            self.tail_newlines -= 1;
        }
    }

    fn tail_lines(&self) -> usize {
        self.tail_newlines + usize::from(self.tail.back().is_some_and(|byte| *byte != b'\n'))
    }

    fn total_lines(&self) -> usize {
        self.total_newlines + usize::from(self.last_byte.is_some_and(|byte| byte != b'\n'))
    }

    fn selected(&self) -> (Vec<u8>, bool) {
        let mut bytes = self.tail.iter().copied().collect::<Vec<_>>();
        let recent_line_bytes = if self.last_byte == Some(b'\n') {
            self.last_line_bytes
        } else {
            self.current_line_bytes
        };
        let partial_line = recent_line_bytes > BOUNDED_OUTPUT_MAX_BYTES;
        if partial_line {
            if bytes.last() == Some(&b'\n') {
                bytes.pop();
            }
            let floor = bytes.len().saturating_sub(BOUNDED_OUTPUT_MAX_BYTES);
            let start = (floor..bytes.len())
                .find(|index| std::str::from_utf8(&bytes[*index..]).is_ok())
                .unwrap_or(bytes.len());
            bytes.drain(..start);
        } else if self.front_clipped
            && let Some(newline) = bytes.iter().position(|byte| *byte == b'\n')
        {
            bytes.drain(..=newline);
        }
        (bytes, partial_line)
    }

    fn format_size(bytes: usize) -> String {
        if bytes < 1024 {
            format!("{bytes}B")
        } else if bytes < 1024 * 1024 {
            format!("{:.1}KB", bytes as f64 / 1024.0)
        } else {
            format!("{:.1}MB", bytes as f64 / (1024.0 * 1024.0))
        }
    }

    pub(super) fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    /// Decoded output appended after `cursor` (a previous `total_bytes`), for
    /// incremental readers such as `wait`. The second value counts bytes of
    /// that range the memory bound already discarded; the complete output is
    /// still in the spill file.
    pub(super) fn delta_since(&self, cursor: usize) -> io::Result<(String, usize)> {
        if let Some(error) = self.stream_error.as_ref() {
            return Err(io::Error::other(error.clone()));
        }
        let new_bytes = self.total_bytes.saturating_sub(cursor);
        let available = new_bytes.min(self.tail.len());
        let mut bytes = self
            .tail
            .range(self.tail.len() - available..)
            .copied()
            .collect::<Vec<_>>();
        // A cursor is always a character boundary; a clipped tail's front may
        // not be, so drop any continuation bytes it starts with.
        let partial = bytes
            .iter()
            .take_while(|byte| (**byte & 0xC0) == 0x80)
            .count();
        bytes.drain(..partial);
        let omitted = new_bytes - available + partial;
        Ok((String::from_utf8_lossy(&bytes).into_owned(), omitted))
    }

    fn persist_temp_to_session_artifact(&mut self) -> io::Result<()> {
        let Some(temp) = self.temp.as_mut() else {
            return Ok(());
        };
        let Some(spec) = self.session_artifact.as_ref() else {
            self.spill_unavailable =
                Some("session artifact storage is unavailable without an active session".into());
            return Err(io::Error::other(self.spill_unavailable.clone().unwrap()));
        };
        temp.flush()?;
        temp.as_file_mut().seek(SeekFrom::Start(0))?;
        let result = codewhale_runtime::artifacts::write_session_artifact_immutable_from_reader(
            &spec.session_id,
            &spec.artifact_id,
            temp.as_file_mut(),
        );
        match result {
            Ok((absolute_path, relative_path, byte_size, digest)) => {
                self.persisted_artifact = Some(PersistedShellArtifact {
                    artifact_id: spec.artifact_id.clone(),
                    session_id: spec.session_id.clone(),
                    complete: true,
                    absolute_path,
                    relative_path,
                    byte_size,
                    digest,
                });
                self.spill_unavailable = None;
                self.temp.take();
                Ok(())
            }
            Err(error) => {
                self.spill_unavailable = Some(spill_unavailable_reason(&error));
                Err(error)
            }
        }
    }

    pub(super) fn retained_raw_bytes(&self) -> Option<(Vec<u8>, usize)> {
        let mut file = if let Some(artifact) = self.persisted_artifact.as_ref() {
            codewhale_runtime::artifacts::open_session_relative(
                &artifact.session_id,
                &artifact.relative_path,
                false,
            )
            .ok()?
            .open_file()
            .ok()?
        } else {
            self.temp.as_ref()?.reopen().ok()?
        };
        let size = file.metadata().ok()?.len();
        let omitted = size.saturating_sub(BOUNDED_OUTPUT_MAX_BYTES as u64);
        file.seek(SeekFrom::Start(omitted)).ok()?;
        let mut bytes = Vec::new();
        file.take(BOUNDED_OUTPUT_MAX_BYTES as u64)
            .read_to_end(&mut bytes)
            .ok()?;
        Some((bytes, usize::try_from(omitted).unwrap_or(usize::MAX)))
    }

    pub(super) fn release_temp(&mut self) {
        if self.persisted_artifact.is_some() || self.selected().0.len() == self.total_bytes {
            self.temp.take();
        }
    }

    pub(super) fn persisted_artifact(&self) -> Option<PersistedShellArtifact> {
        self.persisted_artifact.clone()
    }

    pub(super) fn omitted_notice(&mut self, omitted: usize) -> String {
        if self.stream_finished && self.persisted_artifact.is_none() && self.temp.is_some() {
            let _ = self.persist_temp_to_session_artifact();
        }
        match (
            self.persisted_artifact.as_ref(),
            self.spill_unavailable.as_deref(),
        ) {
            (Some(artifact), _) => format!(
                "[{omitted} bytes of earlier output not retained in memory. Full output saved as artifact {}; {}]\n",
                artifact.artifact_id,
                crate::tools::truncate::spillover_recovery_instruction(Some(&artifact.artifact_id)),
            ),
            (None, Some(reason)) => format!(
                "[{omitted} bytes of earlier output not retained in memory. Full output was not persisted: {reason}]\n"
            ),
            (None, None) if self.temp.is_some() && self.session_artifact.is_some() => format!(
                "[{omitted} bytes of earlier output not retained in memory; full output will be saved as a session artifact when the command finishes]\n"
            ),
            (None, None) => {
                format!("[{omitted} bytes of earlier output not retained in memory]\n")
            }
        }
    }

    pub(super) fn snapshot(&mut self, finalize: bool) -> io::Result<BoundedOutputSnapshot> {
        if let Some(error) = self.stream_error.as_ref() {
            return Err(io::Error::other(error.clone()));
        }
        let (selected, partial_line) = self.selected();
        let retained_bytes = selected.len();
        let truncated = retained_bytes < self.total_bytes;
        let total_lines = self.total_lines();
        let kept_lines = selected.iter().filter(|byte| **byte == b'\n').count()
            + usize::from(selected.last().is_some_and(|byte| *byte != b'\n'));
        let mut content = String::from_utf8(selected).expect("stream decoder emits valid UTF-8");

        if finalize
            && truncated
            && self.stream_finished
            && self.persisted_artifact.is_none()
            && self.temp.is_some()
            && self.session_artifact.is_some()
        {
            self.persist_temp_to_session_artifact()?;
        }
        if truncated && finalize && self.persisted_artifact.is_none() {
            let reason = self.spill_unavailable.as_deref().unwrap_or(
                if self.session_artifact.is_none() {
                    "session artifact storage is unavailable without an active session"
                } else {
                    "the output stream did not close cleanly, so the full output artifact was not saved"
                },
            );
            content.push_str(&format!(
                "\n\n[Showing the last {} of {} lines ({} limit). Full output was not persisted: {reason}]",
                Self::format_size(retained_bytes),
                total_lines,
                Self::format_size(BOUNDED_OUTPUT_MAX_BYTES),
            ));
        } else if truncated
            && finalize
            && let Some(artifact) = self.persisted_artifact.as_ref()
        {
            let recovery =
                crate::tools::truncate::spillover_recovery_instruction(Some(&artifact.artifact_id));
            if partial_line {
                content.push_str(&format!(
                    "\n\n[Showing last {} of line {} (line is {}). Full output saved as artifact {}; {recovery}]",
                    Self::format_size(retained_bytes),
                    total_lines,
                    Self::format_size(self.current_line_bytes),
                    artifact.artifact_id,
                ));
            } else {
                let start = total_lines.saturating_sub(kept_lines) + 1;
                let limit = if self.front_clipped {
                    format!(" ({} limit)", Self::format_size(BOUNDED_OUTPUT_MAX_BYTES))
                } else {
                    String::new()
                };
                content.push_str(&format!(
                    "\n\n[Showing lines {start}-{total_lines} of {total_lines}{limit}. Full output saved as artifact {}; {recovery}]",
                    artifact.artifact_id,
                ));
            }
        }
        Ok(BoundedOutputSnapshot {
            content,
            total_bytes: self.total_bytes,
            retained_bytes,
            truncated,
            persisted_artifact: self.persisted_artifact.clone(),
        })
    }

    #[cfg(test)]
    pub(super) fn retained_memory_bytes(&self) -> usize {
        self.tail.len()
    }
}

/// Human-readable, actionable reason for a failed spill-file creation.
pub(super) fn spill_unavailable_reason(error: &io::Error) -> String {
    match resource_exhaustion_hint(error) {
        Some(hint) => format!("{error} ({hint})"),
        None => error.to_string(),
    }
}

/// When an I/O error looks like host resource exhaustion, name the likely
/// cause and the remedy. Returns `None` for ordinary errors.
pub(super) fn resource_exhaustion_hint(error: &io::Error) -> Option<&'static str> {
    use io::ErrorKind;
    match error.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => {
            return Some("the disk holding the temp dir is full; free space and retry");
        }
        ErrorKind::OutOfMemory => {
            return Some("the host is out of memory; close heavy processes and retry");
        }
        _ => {}
    }
    let code = error.raw_os_error()?;
    // ENOSPC / EDQUOT / EMFILE / ENFILE / ENOMEM / EAGAIN — the codes fork(2),
    // pipe(2), and open(2) return when the machine is thrashing.
    #[cfg(unix)]
    {
        if code == libc::ENOSPC || code == libc::EDQUOT {
            return Some("the disk holding the temp dir is full; free space and retry");
        }
        if code == libc::EMFILE || code == libc::ENFILE {
            return Some(
                "the process or host has run out of file descriptors; close background jobs or raise `ulimit -n` and retry",
            );
        }
        if code == libc::ENOMEM {
            return Some("the host is out of memory; close heavy processes and retry");
        }
        if code == libc::EAGAIN {
            return Some(
                "the host refused to create a process, thread, or pipe (resource limit reached); close heavy processes and retry",
            );
        }
    }
    #[cfg(windows)]
    {
        // ERROR_DISK_FULL, ERROR_HANDLE_DISK_FULL, ERROR_NOT_ENOUGH_MEMORY, ERROR_TOO_MANY_OPEN_FILES
        if code == 112 || code == 39 {
            return Some("the disk holding the temp dir is full; free space and retry");
        }
        if code == 8 {
            return Some("the host is out of memory; close heavy processes and retry");
        }
        if code == 4 {
            return Some(
                "the process has run out of file handles; close background jobs and retry",
            );
        }
    }
    let _ = code;
    None
}

/// Hard in-flight ceiling for one raw shell stream held in memory (#5472).
/// Past this the oldest bytes are dropped — counted, never silently lost — so
/// one chatty command (`cargo build -v`, `git log -p`) cannot grow the process
/// by its entire output. Deliberately far above every consumer of these bytes:
/// the 30 KB tool-result truncation (`shell_output::MAX_OUTPUT_SIZE`), the
/// 1,200-char job-panel tail and the 1 KiB completion tail all fit with three
/// orders of magnitude to spare. The only surface a clip can reach is the
/// durable completion artifact, which records the omission explicitly.
pub(super) const RAW_STREAM_MAX_BYTES: usize = 16 * 1024 * 1024;

/// Extra headroom before a front-drop, so the O(len) compaction runs once per
/// `cap / 4` bytes appended instead of once per chunk.
const RAW_STREAM_DROP_SLACK: usize = RAW_STREAM_MAX_BYTES / 4;

/// Tail retained once a job's output has been *delivered* — the foreground
/// result is already the tool result, or the completion evidence is already
/// written to its session artifact. Everything past this is dead weight for
/// the up-to-1 h the finished record stays listed (#5472 finding 1).
pub(super) const RAW_STREAM_SETTLED_TAIL_BYTES: usize = 64 * 1024;

/// One raw (undecoded) shell stream retained in memory for a live job.
///
/// Bounded two independent ways, which is the whole point of the type:
/// `append` enforces `cap` while the command runs, and `release_to_tail`
/// collapses the buffer the moment its bytes have been delivered. Both record
/// how many leading bytes were discarded so `total_len` — and therefore every
/// `stdout_len` / `byte_length` the model and the artifact see — stays honest.
pub(super) struct RawOutputBuffer {
    data: Vec<u8>,
    dropped: usize,
    cap: usize,
    abandoned: bool,
    spool_on_clip: bool,
    spool: Option<tempfile::NamedTempFile>,
    final_artifact: Option<PersistedShellArtifact>,
}

impl RawOutputBuffer {
    pub(super) fn new() -> Self {
        Self::with_cap(RAW_STREAM_MAX_BYTES)
    }

    pub(super) fn with_cap(cap: usize) -> Self {
        Self {
            data: Vec::new(),
            dropped: 0,
            cap: cap.max(1),
            abandoned: false,
            spool_on_clip: false,
            spool: None,
            final_artifact: None,
        }
    }

    /// Append, returning `false` once nobody will ever read this stream again.
    ///
    /// The reader thread uses that as its exit condition, which is the only way
    /// out when a descendant has escaped the process group and holds the pipe
    /// write-end open: `read()` will never see EOF, so without this the thread
    /// runs — and retains its buffer — for the life of the process (#5472
    /// finding 2).
    pub(super) fn append(&mut self, bytes: &[u8]) -> bool {
        if self.abandoned {
            // Keep the total honest even though the bytes are discarded.
            self.dropped = self.dropped.saturating_add(bytes.len());
            return false;
        }
        if self.spool_on_clip {
            let clipped = self.data.len().saturating_add(bytes.len())
                > self.cap.saturating_add(RAW_STREAM_DROP_SLACK.min(self.cap));
            let write = if let Some(file) = self.spool.as_mut() {
                file.write_all(bytes)
            } else if clipped && self.dropped == 0 {
                tempfile::NamedTempFile::new().and_then(|mut file| {
                    file.write_all(&self.data)?;
                    file.write_all(bytes)?;
                    self.spool = Some(file);
                    Ok(())
                })
            } else {
                Ok(())
            };
            if let Err(error) = write {
                tracing::warn!(%error, "raw shell spill unavailable");
                self.spool.take();
                self.spool_on_clip = false;
            }
        }
        self.data.extend_from_slice(bytes);
        if self.data.len() > self.cap.saturating_add(RAW_STREAM_DROP_SLACK.min(self.cap)) {
            self.drop_front_to(self.cap);
        }
        true
    }

    pub(super) fn for_job(cap: usize, spool_on_clip: bool) -> SharedRawOutput {
        Arc::new(Mutex::new(Self {
            spool_on_clip,
            ..Self::with_cap(cap)
        }))
    }

    pub(super) fn mark_read_error(&mut self) {
        self.abandoned = true;
    }

    pub(super) fn capture_complete(&self) -> bool {
        !self.abandoned && (self.dropped == 0 || self.spool.is_some())
    }

    fn copy_complete(&self, writer: &mut impl Write) -> io::Result<()> {
        if self.abandoned {
            return Err(io::Error::other("the output reader ended before EOF"));
        }
        if let Some(file) = self.spool.as_ref() {
            let copied = io::copy(&mut file.reopen()?, writer)?;
            if copied != self.total_len() as u64 {
                return Err(io::Error::other("raw shell spill is incomplete"));
            }
        } else if self.dropped == 0 {
            writer.write_all(&self.data)?;
        } else {
            return Err(io::Error::other(
                "raw shell output was dropped before publication",
            ));
        }
        Ok(())
    }

    pub(super) fn artifact(&self) -> Option<PersistedShellArtifact> {
        self.final_artifact.clone()
    }

    pub(super) fn publish_complete(
        &mut self,
        stderr: Option<&Self>,
        session: &str,
        key: &str,
    ) -> io::Result<PersistedShellArtifact> {
        let mut file = tempfile::tempfile()?;
        self.copy_complete(&mut file)?;
        if let Some(stderr) = stderr.filter(|raw| raw.total_len() > 0) {
            if self.total_len() != 0 {
                file.write_all(b"\n\n")?;
            }
            file.write_all(b"STDERR:\n")?;
            stderr.copy_complete(&mut file)?;
        }
        file.rewind()?;
        let artifact_id = codewhale_runtime::artifacts::artifact_id_for_tool_call(key);
        let (absolute_path, relative_path, byte_size, digest) =
            codewhale_runtime::artifacts::write_session_artifact_immutable_from_reader(
                session,
                &artifact_id,
                &mut file,
            )?;
        let artifact = PersistedShellArtifact {
            artifact_id,
            complete: true,
            session_id: session.to_owned(),
            absolute_path,
            relative_path,
            byte_size,
            digest,
        };
        self.final_artifact = Some(artifact.clone());
        Ok(artifact)
    }

    /// Give up on this stream: release everything held and stop accepting more.
    ///
    /// Called when the bounded reader join times out. The shell is already
    /// terminal and its result already delivered, so nothing can consume these
    /// bytes; holding them until the writer eventually closes is pure residency.
    pub(super) fn abandon(&mut self) {
        self.abandoned = true;
        self.spool.take();
        self.dropped = self.dropped.saturating_add(self.data.len());
        self.data = Vec::new();
    }

    /// Total bytes this stream has produced, including bytes no longer held.
    pub(super) fn total_len(&self) -> usize {
        self.dropped.saturating_add(self.data.len())
    }

    /// Leading bytes discarded by the in-flight cap or by `release_to_tail`.
    pub(super) fn dropped(&self) -> usize {
        self.dropped
    }

    pub(super) fn retained(&self) -> &[u8] {
        &self.data
    }

    /// Collapse to at most `keep` trailing bytes and give the allocation back.
    /// Called once a job is terminal *and* its output has been delivered.
    pub(super) fn release_to_tail(&mut self, keep: usize) {
        self.spool.take();
        if self.data.len() <= keep {
            return;
        }
        self.drop_front_to(keep);
        self.data.shrink_to_fit();
    }

    fn drop_front_to(&mut self, keep: usize) {
        let mut start = self.data.len().saturating_sub(keep);
        // Snap forward off a UTF-8 continuation byte so the retained slice
        // never begins mid-character (the leading-U+FFFD bug guarded against
        // in `tail_from_buffer`).
        while start < self.data.len() && (self.data[start] & 0xC0) == 0x80 {
            start += 1;
        }
        self.data.drain(..start);
        self.dropped = self.dropped.saturating_add(start);
    }
}

impl Default for RawOutputBuffer {
    fn default() -> Self {
        Self::new()
    }
}

pub(super) type SharedRawOutput = Arc<Mutex<RawOutputBuffer>>;

#[cfg(any(test, feature = "test-support"))]
pub(super) fn new_shared_raw_output() -> SharedRawOutput {
    Arc::new(Mutex::new(RawOutputBuffer::new()))
}

/// Stateful decoder for the raw byte streams of a shell job.
///
/// A read can land in the middle of a multi-byte UTF-8 character, and an
/// excerpt decoded in isolation renders such a character as U+FFFD
/// replacement glyphs. The raw delta path already guarded against that by
/// parking an incomplete trailing sequence at the read cursor (the #1675
/// holdback in the previous `take_delta_from_buffer`); this decoder carries
/// the same holdback per stream instead of per read, so every consumer —
/// deltas, full output, tails — shares the state, and a `last` flag flushes
/// the buffered sequence as U+FFFD exactly once, at true end-of-stream.
#[derive(Default)]
pub(super) struct ShellStreamDecoder {
    pending_utf8: Vec<u8>,
    finished: bool,
}

impl ShellStreamDecoder {
    /// Decode the next chunk of a raw stream. `last` marks end-of-stream: it
    /// flushes a buffered incomplete trailing sequence as replacement
    /// characters instead of holding it for input that will never arrive.
    /// After a `last` call the decoder is spent and returns empty strings.
    pub(super) fn decode(&mut self, bytes: &[u8], last: bool) -> String {
        if self.finished {
            return String::new();
        }
        self.pending_utf8.extend_from_slice(bytes);
        let mut decoded = String::new();
        match std::str::from_utf8(&self.pending_utf8) {
            Ok(valid) => {
                decoded.push_str(valid);
                self.pending_utf8.clear();
                self.finished = last;
                decoded
            }
            // The buffered suffix is an incomplete sequence: keep waiting for
            // the bytes that complete it.
            Err(error) if error.error_len().is_none() && !last => {
                let valid_up_to = error.valid_up_to();
                let valid_prefix = std::str::from_utf8(&self.pending_utf8[..valid_up_to])
                    .expect("Utf8Error::valid_up_to must delimit valid UTF-8");
                decoded.push_str(valid_prefix);
                self.pending_utf8.drain(..valid_up_to);
                decoded
            }
            // Genuinely invalid bytes, or an incomplete sequence at
            // end-of-stream: render the lossy view now.
            Err(_) => {
                decoded.push_str(&String::from_utf8_lossy(&self.pending_utf8));
                self.pending_utf8.clear();
                self.finished = last;
                decoded
            }
        }
    }
}

/// Decode a one-shot byte slice: a fully collected sync-lane stream, or a
/// tail window. `last = false` keeps an incomplete trailing sequence out of
/// the output instead of showing a replacement character for a character the
/// stream has not finished writing yet.
pub(super) fn decode_shell_bytes(bytes: &[u8], last: bool) -> String {
    decode_shell_bytes_with_legacy(bytes, last, system_legacy_encoding())
}

fn decode_shell_bytes_with_legacy(
    bytes: &[u8],
    last: bool,
    legacy_encoding: Option<&'static Encoding>,
) -> String {
    match std::str::from_utf8(bytes) {
        Ok(valid) => valid.to_owned(),
        Err(err) if !last && err.error_len().is_none() => {
            ShellStreamDecoder::default().decode(bytes, false)
        }
        Err(_) => match legacy_encoding {
            Some(encoding) => decode_legacy_bytes(encoding, bytes),
            None => ShellStreamDecoder::default().decode(bytes, last),
        },
    }
}

fn decode_legacy_bytes(encoding: &'static Encoding, bytes: &[u8]) -> String {
    let mut decoder = encoding.new_decoder_without_bom_handling();
    let capacity = decoder
        .max_utf8_buffer_length(bytes.len())
        .unwrap_or(bytes.len().saturating_mul(3).saturating_add(3));
    let mut decoded = String::with_capacity(capacity);
    let mut offset = 0;
    loop {
        let (result, read, _) = decoder.decode_to_string(&bytes[offset..], &mut decoded, true);
        offset += read;
        if result == CoderResult::InputEmpty {
            return decoded;
        }
        decoded.reserve(capacity.max(4));
    }
}

#[cfg(windows)]
fn system_legacy_encoding() -> Option<&'static Encoding> {
    #[cfg(test)]
    if let Some(encoding) = system_legacy_encoding_override() {
        return Some(encoding);
    }
    // SAFETY: GetACP takes no arguments and has no caller-owned lifetime.
    legacy_encoding_for_code_page(unsafe { windows::Win32::Globalization::GetACP() })
}

#[cfg(not(windows))]
fn system_legacy_encoding() -> Option<&'static Encoding> {
    #[cfg(test)]
    if let Some(encoding) = system_legacy_encoding_override() {
        return Some(encoding);
    }
    None
}

#[cfg(test)]
fn system_legacy_encoding_override() -> Option<&'static Encoding> {
    SYSTEM_LEGACY_ENCODING_OVERRIDE.with(|slot| *slot.borrow())
}

/// Test seam: makes [`system_legacy_encoding`] report `encoding` until the
/// returned guard drops, so platform-neutral tests can drive the real decode
/// paths as if a legacy mapping were available on hosts whose real mapping is
/// `None` (every non-Windows host). Only the in-crate tests drive it, so
/// unlike the `test-support` seams it is gated `#[cfg(test)]` and compiled
/// out of every non-test build. Thread-local, so concurrent tests keep the
/// platform's real mapping; do not nest overrides on one thread.
#[cfg(test)]
pub(super) fn override_system_legacy_encoding(
    encoding: &'static Encoding,
) -> SystemLegacyEncodingOverride {
    SYSTEM_LEGACY_ENCODING_OVERRIDE.with(|slot| *slot.borrow_mut() = Some(encoding));
    SystemLegacyEncodingOverride
}

/// Resets the mapping override on drop; see
/// [`override_system_legacy_encoding`].
#[cfg(test)]
pub(super) struct SystemLegacyEncodingOverride;

#[cfg(test)]
impl Drop for SystemLegacyEncodingOverride {
    fn drop(&mut self) {
        SYSTEM_LEGACY_ENCODING_OVERRIDE.with(|slot| *slot.borrow_mut() = None);
    }
}

#[cfg(test)]
thread_local! {
    static SYSTEM_LEGACY_ENCODING_OVERRIDE: std::cell::RefCell<Option<&'static Encoding>> =
        const { std::cell::RefCell::new(None) };
}

/// Best-effort mapping for the Windows ANSI process code page. This is only a
/// fallback after UTF-8 decoding fails: it cannot identify OEM code pages or
/// arbitrary encodings selected independently by a child program.
// Only the Windows `system_legacy_encoding` calls this in production; the
// mapping table itself is exercised cross-platform by the unit tests.
#[cfg(any(windows, test))]
fn legacy_encoding_for_code_page(code_page: u32) -> Option<&'static Encoding> {
    match code_page {
        65001 => None,
        874 => Some(encoding_rs::WINDOWS_874),
        932 => Some(encoding_rs::SHIFT_JIS),
        936 => Some(encoding_rs::GBK),
        949 => Some(encoding_rs::EUC_KR),
        950 => Some(encoding_rs::BIG5),
        1250 => Some(encoding_rs::WINDOWS_1250),
        1251 => Some(encoding_rs::WINDOWS_1251),
        1252 => Some(encoding_rs::WINDOWS_1252),
        1253 => Some(encoding_rs::WINDOWS_1253),
        1254 => Some(encoding_rs::WINDOWS_1254),
        1255 => Some(encoding_rs::WINDOWS_1255),
        1256 => Some(encoding_rs::WINDOWS_1256),
        1257 => Some(encoding_rs::WINDOWS_1257),
        1258 => Some(encoding_rs::WINDOWS_1258),
        _ => None,
    }
}

/// Decode and remove the next delta of a raw output stream.
///
/// Returns the decoded delta, how many raw bytes it consumed (bytes parked in
/// the decoder's incomplete-sequence buffer included, so callers keep honest
/// progress accounting), and the stream's total length including bytes the
/// memory bound already discarded. The cursor is an absolute offset into the
/// stream; bytes the bound already discarded can never be delivered as a
/// delta, so the read skips forward over them rather than re-sending the
/// retained tail as if it were new.
pub(super) fn take_delta_from_buffer(
    buffer: &SharedRawOutput,
    cursor: &mut usize,
    decoder: &mut ShellStreamDecoder,
    last: bool,
) -> (String, usize, usize) {
    let guard = buffer.lock().unwrap_or_else(|e| e.into_inner());
    let total = guard.total_len();
    let start_abs = (*cursor).max(guard.dropped()).min(total);
    let start = start_abs - guard.dropped();
    let retained = guard.retained();
    // Clone only the unread portion (the delta), not the entire accumulated buffer.
    // Long-running processes can produce megabytes of output; cloning the full
    // buffer on every poll held the ShellManager mutex for O(total_bytes) time.
    let delta = retained[start..].to_vec();
    *cursor = start_abs + delta.len();
    drop(guard);
    let delta_len = delta.len();
    (decoder.decode(&delta, last), delta_len, total)
}

/// Read only the tail of a raw output buffer and return (total_len, tail).
///
/// Avoids cloning the full buffer when only a trailing excerpt is needed
/// (e.g. for the job-panel display). `max_tail_chars` is in Unicode scalar
/// values; the byte window over-reads by a small margin so the alignment
/// logic in [`stable_utf8_tail_start`] can keep whole characters instead of
/// cutting one at the window edge. While the stream is running
/// (`last = false`) an incomplete trailing sequence is held back rather than
/// shown as a replacement character.
pub(super) fn tail_from_buffer(
    buffer: &SharedRawOutput,
    max_tail_chars: usize,
    last: bool,
) -> (usize, String) {
    let guard = buffer.lock().unwrap_or_else(|e| e.into_inner());
    // The reported length is the stream's total, not what is still held: a
    // released or clipped buffer must not make the model believe the command
    // printed less than it did.
    let total = guard.total_len();
    let tail = tail_from_bytes(guard.retained(), max_tail_chars, last);
    (total, tail)
}

/// Same alignment and decode rules as [`tail_from_buffer`] for an already
/// copied byte slice.
pub(super) fn tail_from_bytes(bytes: &[u8], max_tail_chars: usize, last: bool) -> String {
    // Over-estimate byte count (4 bytes per char worst case for UTF-8) plus a
    // margin so a window-edge character can be recognized and kept whole.
    let bytes_to_read = max_tail_chars.saturating_mul(4).saturating_add(16);
    let raw_start = bytes.len().saturating_sub(bytes_to_read);
    let tail_str = match stable_utf8_tail_start(bytes, raw_start, last) {
        Some(aligned_start) => decode_shell_bytes(&bytes[aligned_start..], last),
        None => decode_shell_bytes(&bytes[raw_start..], last),
    };
    tail_text(&tail_str, max_tail_chars)
}

/// Where a tail window may start so its first byte is not a stray UTF-8
/// continuation byte (`Some`), or `None` when the window edge genuinely cuts
/// broken bytes and the lossy view of `bytes[raw_start..]` is the honest
/// rendering.
fn stable_utf8_tail_start(bytes: &[u8], raw_start: usize, last: bool) -> Option<usize> {
    let mut aligned_start = raw_start;
    while aligned_start < bytes.len() && (bytes[aligned_start] & 0xC0) == 0x80 {
        aligned_start += 1;
    }

    if aligned_start != raw_start {
        if aligned_start == bytes.len() {
            return None;
        }
        // The window edge cut into a character: back up onto its start byte
        // and treat it as a clean cut only when those bytes are one whole,
        // valid character. A cut-but-valid character is dropped silently (the
        // window over-reads, and the display trims from the end anyway); a
        // broken one must stay visible as replacement bytes.
        let mut character_start = raw_start;
        let lower_bound = raw_start.saturating_sub(3);
        while character_start > lower_bound && (bytes[character_start] & 0xC0) == 0x80 {
            character_start -= 1;
        }
        if std::str::from_utf8(&bytes[character_start..aligned_start]).is_err() {
            return None;
        }
    }

    match std::str::from_utf8(&bytes[aligned_start..]) {
        Ok(_) => Some(aligned_start),
        // Valid so far with an incomplete trailing sequence: while the stream
        // is running that trailing sequence belongs to a character still being
        // written, not to broken output.
        Err(error) if !last && error.error_len().is_none() => Some(aligned_start),
        Err(_) => None,
    }
}

pub(super) fn tail_text(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let tail = text
        .chars()
        .rev()
        .take(max_chars)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<String>();
    format!("...{tail}")
}

/// Sentences about what a sandboxed program did to Git metadata, ready to
/// follow the program's own output.
pub(super) fn sandbox_notice(
    sandbox: &mut Option<codewhale_sandbox::ScratchDir>,
) -> Option<String> {
    notice_text(&sandbox.take()?.finish())
}

/// The same for a program that keeps running.
pub fn running_sandbox_notice(
    sandbox: &mut Option<codewhale_sandbox::ScratchDir>,
) -> Option<String> {
    notice_text(&sandbox.as_mut()?.check())
}

/// The notices that ended up in the output of a finished job.
pub fn sandbox_notices_in(output: &str) -> String {
    let notices: Vec<String> = output
        .lines()
        .filter_map(|line| line.strip_prefix("[Codewhale] "))
        .map(str::to_string)
        .collect();
    notice_text(&notices).unwrap_or_default()
}

fn notice_text(notices: &[String]) -> Option<String> {
    (!notices.is_empty()).then(|| format!("\n[Codewhale] {}\n", notices.join("\n[Codewhale] ")))
}

pub(super) fn with_sandbox_notices(
    result: anyhow::Result<super::ShellResult>,
    env: &mut codewhale_sandbox::ExecEnv,
) -> anyhow::Result<super::ShellResult> {
    let Some(notice) = sandbox_notice(&mut env.scratch) else {
        return result;
    };
    match result {
        Ok(mut result) => {
            result.stderr_len += notice.len();
            result.stderr.push_str(&notice);
            Ok(result)
        }
        Err(error) => {
            let message = format!("{error}{notice}");
            Err(error.context(message))
        }
    }
}

impl super::BackgroundShell {
    pub(super) fn finish_sandbox(&mut self) {
        let Some(notice) = sandbox_notice(&mut self.scratch) else {
            return;
        };
        self.stdout_buffer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .append(notice.as_bytes());
        if let Some(output) = &self.bounded_output {
            output
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .append_notice(&notice);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BOUNDED_OUTPUT_MAX_BYTES, BOUNDED_OUTPUT_MAX_LINES, BOUNDED_OUTPUT_RETAIN_BYTES,
        BoundedOutputAccumulator, RAW_STREAM_MAX_BYTES, RawOutputBuffer, SessionArtifactSpec,
        SharedRawOutput, ShellStreamDecoder, decode_shell_bytes, decode_shell_bytes_with_legacy,
        legacy_encoding_for_code_page, stable_utf8_tail_start, tail_from_buffer,
        take_delta_from_buffer,
    };
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    #[test]
    fn notices_are_found_after_the_output_of_a_job() {
        let notice = super::notice_text(&["One.".to_string(), "Two.".to_string()]).expect("text");
        let output = format!("running{notice}");
        assert_eq!(super::sandbox_notices_in(&output), notice);
        assert_eq!(super::sandbox_notices_in("running\n"), "");
    }

    #[test]
    fn a_cancelled_tool_stays_cancelled_with_a_notice() {
        use crate::tools::spec::ToolError;
        let error =
            super::super::error_with_notice(ToolError::cancelled("stopped"), Some(" Look."));
        assert!(
            matches!(&error, ToolError::Cancelled { message } if message == "stopped Look."),
            "{error:?}"
        );
    }

    struct TestArtifactRootGuard {
        _lock: std::sync::MutexGuard<'static, ()>,
        previous: Option<PathBuf>,
        _dir: tempfile::TempDir,
    }

    impl TestArtifactRootGuard {
        fn new() -> Self {
            let lock = codewhale_runtime::artifacts::TEST_ARTIFACT_SESSIONS_GUARD
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            let dir = tempfile::tempdir().expect("tempdir");
            let previous = codewhale_runtime::artifacts::set_test_artifact_sessions_root(Some(
                dir.path().join("sessions"),
            ));
            Self {
                _lock: lock,
                previous,
                _dir: dir,
            }
        }
    }

    impl Drop for TestArtifactRootGuard {
        fn drop(&mut self) {
            codewhale_runtime::artifacts::set_test_artifact_sessions_root(self.previous.take());
        }
    }

    fn test_artifact_spec(name: &str) -> SessionArtifactSpec {
        SessionArtifactSpec {
            session_id: "session-test".to_string(),
            artifact_id: codewhale_runtime::artifacts::artifact_id_for_tool_call(name),
        }
    }

    fn raw(bytes: &[u8]) -> SharedRawOutput {
        let mut buffer = RawOutputBuffer::new();
        buffer.append(bytes);
        Arc::new(Mutex::new(buffer))
    }

    fn append(buffer: &SharedRawOutput, bytes: &[u8]) {
        buffer.lock().unwrap().append(bytes);
    }

    #[test]
    fn delta_holds_back_an_incomplete_trailing_utf8_sequence() {
        // "宽" is three bytes; deliver two of them, then the rest.
        let wide = "宽".as_bytes();
        let buffer = raw(b"ok ");
        append(&buffer, &wide[..2]);
        let mut cursor = 0usize;
        let mut decoder = ShellStreamDecoder::default();

        let (delta, delta_len, total) =
            take_delta_from_buffer(&buffer, &mut cursor, &mut decoder, false);
        assert_eq!(delta, "ok ", "the split character stays buffered");
        assert_eq!(delta_len, 5, "the raw cursor consumed every buffered byte");
        assert_eq!(total, 5, "total still reports every buffered byte");
        assert_eq!(cursor, 5);

        append(&buffer, &wide[2..]);
        let (delta, delta_len, _) =
            take_delta_from_buffer(&buffer, &mut cursor, &mut decoder, false);
        assert_eq!(delta, "宽");
        assert_eq!(delta_len, 1, "only the completing bytes count as new");
    }

    #[test]
    fn delta_does_not_stall_on_genuinely_invalid_bytes() {
        // A lone 0xFF is never a valid start byte: passing it through as a
        // replacement character keeps binary output flowing instead of
        // parking the cursor forever.
        let buffer = raw(&[b'a', 0xFF, b'b']);
        let mut cursor = 0usize;
        let mut decoder = ShellStreamDecoder::default();
        let (delta, delta_len, total) =
            take_delta_from_buffer(&buffer, &mut cursor, &mut decoder, false);
        assert_eq!(delta, "a\u{FFFD}b");
        assert_eq!(delta_len, 3);
        assert_eq!(cursor, total);
    }

    #[test]
    fn stream_decoder_preserves_utf8_split_across_poll_boundaries() {
        // 中 = E4 B8 AD, 文 = E6 96 87; every poll lands mid-character and
        // the final poll carries `last`.
        let bytes = "中文".as_bytes();
        let mut decoder = ShellStreamDecoder::default();
        let first = decoder.decode(&bytes[..1], false);
        let second = decoder.decode(&bytes[1..4], false);
        let third = decoder.decode(&bytes[4..], true);

        let combined = format!("{first}{second}{third}");
        assert_eq!(combined, "中文");
        assert!(!combined.contains('\u{FFFD}'));
    }

    #[test]
    fn stream_decoder_renders_truncated_utf8_only_at_end_of_stream() {
        assert_eq!(
            decode_shell_bytes_with_legacy(b"ready \xE4", false, None),
            "ready ",
            "a running stream must not show a replacement character for a \
             character it has not finished writing"
        );
        assert_eq!(
            decode_shell_bytes_with_legacy(b"ready \xE4", true, None),
            "ready \u{FFFD}",
            "true end-of-stream renders the truncated character as U+FFFD"
        );
        assert_eq!(
            ShellStreamDecoder::default().decode(b"ready \xE4", false),
            "ready "
        );
        assert_eq!(
            ShellStreamDecoder::default().decode(b"ready \xE4", true),
            "ready \u{FFFD}"
        );
    }

    // === #5472: in-memory retention bounds for the raw `Bash` streams ===

    #[test]
    fn raw_buffer_caps_in_flight_bytes_and_keeps_the_total_honest() {
        let mut buffer = RawOutputBuffer::with_cap(1_024);
        // 4 MiB through a 1 KiB cap: the analogue of `cargo build -v` through
        // the 16 MiB production ceiling.
        for _ in 0..1_024 {
            buffer.append(&[b'x'; 4_096]);
        }
        let produced = 1_024 * 4_096;
        assert_eq!(
            buffer.total_len(),
            produced,
            "the stream's length must survive the bound"
        );
        assert_eq!(buffer.dropped(), produced - buffer.retained().len());
        assert!(
            buffer.retained().len() <= 1_024 + 1_024 / 4,
            "retained {} exceeded cap + slack",
            buffer.retained().len()
        );
    }

    #[test]
    fn raw_buffer_release_collapses_to_a_tail_and_reports_the_omission() {
        let mut buffer = RawOutputBuffer::new();
        buffer.append(&[b'y'; 200_000]);
        assert_eq!(buffer.dropped(), 0, "200 KB is under the in-flight ceiling");

        buffer.release_to_tail(1_000);
        assert_eq!(buffer.retained().len(), 1_000);
        assert_eq!(buffer.dropped(), 199_000);
        assert_eq!(
            buffer.total_len(),
            200_000,
            "releasing memory must not rewrite how much the command printed"
        );
    }

    #[test]
    fn raw_buffer_never_retains_a_split_character() {
        let mut buffer = RawOutputBuffer::with_cap(8);
        // Each "宽" is 3 bytes, so a byte-exact tail would land mid-character.
        for _ in 0..64 {
            buffer.append("宽".as_bytes());
        }
        assert!(
            std::str::from_utf8(buffer.retained()).is_ok(),
            "front-drop must snap off continuation bytes"
        );

        let mut released = RawOutputBuffer::new();
        for _ in 0..64 {
            released.append("宽".as_bytes());
        }
        released.release_to_tail(10);
        assert!(std::str::from_utf8(released.retained()).is_ok());
    }

    #[test]
    fn delta_skips_bytes_the_bound_already_discarded() {
        // A consumer that stops reading while output keeps arriving must be
        // moved forward, not handed the retained tail as if it were new bytes.
        let buffer = Arc::new(Mutex::new(RawOutputBuffer::with_cap(16)));
        append(&buffer, b"first-chunk-that-will-be-dropped-entirely");
        let mut cursor = 0usize;
        let mut decoder = ShellStreamDecoder::default();
        let (_, delta_len, total) =
            take_delta_from_buffer(&buffer, &mut cursor, &mut decoder, false);
        let dropped = buffer.lock().unwrap().dropped();
        assert!(dropped > 0, "the cap must have clipped the front");
        assert_eq!(cursor, total, "cursor lands at the stream's true position");
        assert_eq!(
            delta_len,
            total - dropped,
            "only bytes still held can be delivered"
        );

        append(&buffer, b"tail");
        let (delta, delta_len, _) =
            take_delta_from_buffer(&buffer, &mut cursor, &mut decoder, false);
        assert_eq!(delta, "tail");
        assert_eq!(delta_len, 4);
    }

    #[test]
    fn tail_reports_the_stream_total_not_the_retained_length() {
        let buffer = Arc::new(Mutex::new(RawOutputBuffer::new()));
        append(&buffer, b"abcdefghij");
        buffer.lock().unwrap().release_to_tail(4);
        let (total, tail) = tail_from_buffer(&buffer, 100, true);
        assert_eq!(total, 10, "stdout_len must not shrink when memory is freed");
        assert_eq!(tail, "ghij");
    }

    #[test]
    fn tail_decoder_does_not_split_utf8_character() {
        let buffer = raw("prefix中文尾部".as_bytes());
        let (_, tail) = tail_from_buffer(&buffer, 4, true);
        assert_eq!(tail, "...中文尾部");
        assert!(!tail.contains('\u{FFFD}'));
    }

    #[test]
    fn long_utf8_tail_starts_on_a_character_boundary() {
        let text = format!("{}中文尾部", "界".repeat(64));
        let bytes = text.into_bytes();
        let unaligned = bytes.len() - 31;
        assert_eq!(bytes[unaligned] & 0xC0, 0x80);
        let aligned = stable_utf8_tail_start(&bytes, unaligned, true)
            .expect("UTF-8 continuation must align to the next character");
        assert!(std::str::from_utf8(&bytes[aligned..]).is_ok());
        let buffer = raw(&bytes);

        let (_, tail) = tail_from_buffer(&buffer, 4, true);

        assert_eq!(tail, "...中文尾部");
        assert!(!tail.contains('\u{FFFD}'));
    }

    #[test]
    fn running_tail_holds_back_incomplete_trailing_utf8() {
        let buffer = raw(b"progress \xE4");
        let (_, tail) = tail_from_buffer(&buffer, 100, false);
        assert_eq!(tail, "progress ");
        assert!(!tail.contains('\u{FFFD}'));

        append(&buffer, &[0xB8, 0xAD]);
        let (_, tail) = tail_from_buffer(&buffer, 100, true);
        assert_eq!(tail, "progress 中");
        assert!(!tail.contains('\u{FFFD}'));
    }

    #[test]
    fn abandoning_a_stream_releases_it_and_stops_the_reader() {
        let mut buffer = RawOutputBuffer::new();
        assert!(buffer.append(&[b'a'; 5_000]), "a live stream keeps reading");
        buffer.abandon();

        assert_eq!(buffer.retained().len(), 0, "held bytes are released");
        assert_eq!(
            buffer.total_len(),
            5_000,
            "the stream's length survives the release"
        );
        assert!(
            !buffer.append(&[b'b'; 100]),
            "an abandoned stream tells the reader thread to exit"
        );
        assert_eq!(buffer.retained().len(), 0, "and retains nothing further");
        assert_eq!(
            buffer.total_len(),
            5_100,
            "bytes that arrive after the give-up are still counted, not hidden"
        );
    }

    #[test]
    fn raw_stream_ceiling_clears_every_downstream_bound() {
        // The clip must be unreachable by the model-visible surfaces: the 30 KB
        // result truncation, the 1,200-char job tail, the 1 KiB completion tail.
        const { assert!(RAW_STREAM_MAX_BYTES > 30_000 * 100) };
        const { assert!(super::RAW_STREAM_SETTLED_TAIL_BYTES > 30_000) };
    }

    #[test]
    fn bounded_output_keeps_last_two_thousand_complete_lines() {
        let _root = TestArtifactRootGuard::new();
        let source = (0..=BOUNDED_OUTPUT_MAX_LINES)
            .map(|index| format!("line-{index}"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut output =
            BoundedOutputAccumulator::new_in(None, Some(test_artifact_spec("lines-2001")));
        output.append(source.as_bytes()).expect("append");
        output.finish().expect("finish");
        let snapshot = output.snapshot(true).expect("snapshot");
        assert!(snapshot.truncated);
        assert!(snapshot.content.starts_with("line-1\n"));
        assert!(snapshot.content.contains("Showing lines 2-401 of 401"));
        assert!(snapshot.content.contains("retrieve_tool_result"));
        assert!(!snapshot.content.contains("codewhale-bash-"));
        let artifact = snapshot.persisted_artifact.expect("session artifact");
        assert_eq!(artifact.artifact_id, "art_lines-2001");
        assert_eq!(
            std::fs::read(&artifact.absolute_path).expect("read artifact"),
            source.as_bytes()
        );
    }

    #[test]
    fn bounded_output_streams_raw_full_output_and_bounds_decoded_tail() {
        let _root = TestArtifactRootGuard::new();
        let raw = vec![0xFF; 2 * 1024 * 1024];
        let mut output =
            BoundedOutputAccumulator::new_in(None, Some(test_artifact_spec("raw-2mb")));
        let scratch_path = output
            .temp
            .as_ref()
            .expect("scratch temp")
            .path()
            .to_path_buf();
        for chunk in raw.chunks(4_096) {
            output.append(chunk).expect("append");
            assert!(output.retained_memory_bytes() <= BOUNDED_OUTPUT_MAX_BYTES + 4);
        }
        output.finish().expect("finish");
        let snapshot = output.snapshot(true).expect("snapshot");
        assert!(snapshot.truncated);
        assert!(snapshot.retained_bytes <= BOUNDED_OUTPUT_MAX_BYTES);
        assert!(snapshot.content.contains('\u{FFFD}'));
        assert!(!scratch_path.exists());
        let artifact = snapshot.persisted_artifact.expect("session artifact");
        assert_eq!(
            std::fs::read(&artifact.absolute_path).expect("read full output"),
            raw
        );
    }

    #[test]
    fn bounded_output_delta_since_returns_only_new_bytes() {
        let mut output = BoundedOutputAccumulator::new_in(None, None);
        output.append(b"first\n").expect("append");
        let cursor = output.total_bytes();
        assert_eq!(output.delta_since(0).expect("delta").0, "first\n");
        output.append(b"second\n").expect("append");
        assert_eq!(
            output.delta_since(cursor).expect("delta"),
            ("second\n".to_string(), 0)
        );
        assert_eq!(
            output.delta_since(output.total_bytes()).expect("delta"),
            (String::new(), 0)
        );

        let mut output = BoundedOutputAccumulator::new_in(None, None);
        output.append(b"a").expect("append");
        output
            .append("é".repeat(BOUNDED_OUTPUT_MAX_BYTES).as_bytes())
            .expect("append");
        let total = output.total_bytes();
        let (delta, omitted) = output.delta_since(0).expect("delta");
        assert!(!delta.contains('\u{FFFD}'));
        assert_eq!(delta.len() + omitted, total);
        assert!(delta.len() <= BOUNDED_OUTPUT_RETAIN_BYTES);
    }

    #[test]
    fn bounded_output_omitted_notice_names_session_artifact_not_temp_path() {
        let _root = TestArtifactRootGuard::new();
        let mut output =
            BoundedOutputAccumulator::new_in(None, Some(test_artifact_spec("omitted-delta")));
        let notice = output.omitted_notice(42);
        assert!(notice.starts_with("[42 bytes"), "{notice}");
        assert!(notice.contains("session artifact"), "{notice}");
        assert!(!notice.contains("codewhale-bash-"), "{notice}");

        output.append(b"payload").expect("append");
        output.finish().expect("finish");
        let finished_notice = output.omitted_notice(42);
        assert!(
            finished_notice.contains("art_omitted-delta"),
            "{finished_notice}"
        );
        assert!(
            finished_notice.contains("retrieve_tool_result"),
            "{finished_notice}"
        );
        assert!(
            !finished_notice.contains("codewhale-bash-"),
            "{finished_notice}"
        );

        let missing = tempfile::tempdir().expect("tempdir").path().join("gone");
        let mut unspilled =
            BoundedOutputAccumulator::new_in(Some(&missing), Some(test_artifact_spec("unspilled")));
        let notice = unspilled.omitted_notice(7);
        assert!(notice.contains("not persisted"), "{notice}");
    }

    #[test]
    fn bounded_output_huge_terminal_line_matches_upstream_notice() {
        let _root = TestArtifactRootGuard::new();
        let mut source = vec![b'x'; BOUNDED_OUTPUT_MAX_BYTES + 1_024];
        source.push(b'\n');
        let mut output =
            BoundedOutputAccumulator::new_in(None, Some(test_artifact_spec("huge-line")));
        output.append(&source).expect("append");
        output.finish().expect("finish");
        let snapshot = output.snapshot(true).expect("snapshot");
        assert!(snapshot.content.contains("Showing last 16.0KB of line 1"));
        assert!(snapshot.content.contains("line is 0B"));
        assert!(snapshot.content.contains("art_huge-line"));
        assert!(snapshot.content.contains("retrieve_tool_result"));
        assert!(!snapshot.content.contains("codewhale-bash-"));
        let artifact = snapshot.persisted_artifact.expect("session artifact");
        assert_eq!(
            std::fs::read(&artifact.absolute_path).expect("read artifact"),
            source
        );
    }

    #[test]
    fn unclosed_stream_overflow_returns_tail_instead_of_error() {
        let _root = TestArtifactRootGuard::new();
        let source = (0..=BOUNDED_OUTPUT_MAX_LINES)
            .map(|index| format!("line-{index}"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut output =
            BoundedOutputAccumulator::new_in(None, Some(test_artifact_spec("unclosed")));
        output.append(source.as_bytes()).expect("append");
        let snapshot = output
            .snapshot(true)
            .expect("unclosed stream still yields output");
        assert!(snapshot.truncated);
        assert!(snapshot.persisted_artifact.is_none());
        assert!(
            snapshot.content.contains("Full output was not persisted"),
            "{}",
            snapshot.content
        );
    }

    #[test]
    fn spill_failure_is_soft_and_names_the_reason() {
        let missing =
            std::env::temp_dir().join(format!("codewhale-missing-spill-{}", std::process::id()));
        let mut output =
            BoundedOutputAccumulator::new_in(Some(&missing), Some(test_artifact_spec("missing-1")));
        let reason = output.spill_unavailable().expect("spill unavailable");
        assert!(!reason.is_empty(), "reason must name the io error");

        output.append(b"ok\n").expect("append works without spill");
        output.finish().expect("finish works without spill");
        let short = output.snapshot(true).expect("snapshot");
        assert_eq!(short.content, "ok\n");
        assert!(!short.truncated);
        assert!(short.persisted_artifact.is_none());

        let source = (0..=BOUNDED_OUTPUT_MAX_LINES)
            .map(|index| format!("line-{index}"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut output =
            BoundedOutputAccumulator::new_in(Some(&missing), Some(test_artifact_spec("missing-2")));
        output.append(source.as_bytes()).expect("append");
        output.finish().expect("finish");
        let snapshot = output.snapshot(true).expect("snapshot");
        assert!(snapshot.truncated);
        assert!(snapshot.content.starts_with("line-1\n"));
        assert!(
            snapshot.content.contains("Full output was not persisted:"),
            "{}",
            snapshot.content
        );
        assert!(!snapshot.content.contains("Full output: "));
        assert!(snapshot.persisted_artifact.is_none());
    }

    #[test]
    fn resource_exhaustion_hint_names_disk_descriptors_and_memory() {
        use std::io::{Error, ErrorKind};
        assert!(
            super::resource_exhaustion_hint(&Error::from(ErrorKind::StorageFull))
                .expect("storage full")
                .contains("disk")
        );
        assert!(
            super::resource_exhaustion_hint(&Error::from(ErrorKind::OutOfMemory))
                .expect("oom")
                .contains("memory")
        );
        #[cfg(unix)]
        {
            assert!(
                super::resource_exhaustion_hint(&Error::from_raw_os_error(libc::ENOSPC))
                    .expect("enospc")
                    .contains("disk")
            );
            assert!(
                super::resource_exhaustion_hint(&Error::from_raw_os_error(libc::EMFILE))
                    .expect("emfile")
                    .contains("file descriptors")
            );
            assert!(
                super::resource_exhaustion_hint(&Error::from_raw_os_error(libc::EAGAIN))
                    .expect("eagain")
                    .contains("retry")
            );
        }
        assert!(super::resource_exhaustion_hint(&Error::from(ErrorKind::NotFound)).is_none());
        assert!(
            super::resource_exhaustion_hint(&Error::from(ErrorKind::PermissionDenied)).is_none()
        );
    }

    // === Windows ANSI code page fallback for raw shell output ===

    #[test]
    fn ansi_code_page_mapping_includes_supported_encodings() {
        let cases = [
            (874, Some(encoding_rs::WINDOWS_874)),
            (932, Some(encoding_rs::SHIFT_JIS)),
            (936, Some(encoding_rs::GBK)),
            (949, Some(encoding_rs::EUC_KR)),
            (950, Some(encoding_rs::BIG5)),
            (1250, Some(encoding_rs::WINDOWS_1250)),
            (1251, Some(encoding_rs::WINDOWS_1251)),
            (1252, Some(encoding_rs::WINDOWS_1252)),
            (1253, Some(encoding_rs::WINDOWS_1253)),
            (1254, Some(encoding_rs::WINDOWS_1254)),
            (1255, Some(encoding_rs::WINDOWS_1255)),
            (1256, Some(encoding_rs::WINDOWS_1256)),
            (1257, Some(encoding_rs::WINDOWS_1257)),
            (1258, Some(encoding_rs::WINDOWS_1258)),
            // UTF-8 is handled by the strict path, not a legacy decoder.
            (65001, None),
            // OEM code pages are deliberately unmapped: the fallback covers
            // only the ANSI code page.
            (437, None),
        ];

        for (code_page, expected) in cases {
            assert_eq!(legacy_encoding_for_code_page(code_page), expected);
        }
    }

    #[test]
    fn decode_shell_bytes_returns_valid_utf8_unchanged_on_every_platform() {
        assert_eq!(decode_shell_bytes(b"plain ascii\n", true), "plain ascii\n");
        assert_eq!(decode_shell_bytes("中文\n".as_bytes(), true), "中文\n");
    }

    #[test]
    fn decode_shell_bytes_prefers_strict_utf8_over_the_legacy_encoding() {
        // These bytes decode under GBK too; strict UTF-8 must win and stay
        // byte-exact.
        let text = "中文 exits\n";
        assert_eq!(
            decode_shell_bytes_with_legacy(text.as_bytes(), true, Some(encoding_rs::GBK)),
            text
        );
    }

    #[test]
    fn decode_shell_bytes_falls_back_to_the_legacy_encoding_on_invalid_utf8() {
        let (encoded, _, had_errors) = encoding_rs::GBK.encode("错误: 中文输出\n");
        assert!(!had_errors);
        assert!(
            std::str::from_utf8(&encoded).is_err(),
            "GBK bytes must not be valid UTF-8 for this test"
        );
        assert_eq!(
            decode_shell_bytes_with_legacy(&encoded, true, Some(encoding_rs::GBK)),
            "错误: 中文输出\n"
        );
    }

    #[test]
    fn decode_shell_bytes_without_a_mapping_degrades_to_lossy_replacement() {
        let (encoded, _, had_errors) = encoding_rs::GBK.encode("错误\n");
        assert!(!had_errors);
        let decoded = decode_shell_bytes_with_legacy(&encoded, true, None);
        assert!(decoded.contains('\u{FFFD}'), "{decoded}");
    }

    /// Runs only on Windows CI: exercises the real process ANSI code page.
    /// Proves the wiring end to end — bytes that are not valid UTF-8 must
    /// decode through the mapped ACP encoding, and must keep the previous
    /// lossy behavior when the ACP is unmapped (UTF-8 or OEM). The mapped
    /// expectation composes the production entry point with a direct legacy
    /// decode of the same bytes, so this asserts that the ACP is engaged;
    /// the decode semantics themselves are covered by the platform-neutral
    /// tests above and by upstream Windows CI.
    #[cfg(windows)]
    #[test]
    fn decode_shell_bytes_engages_the_process_ansi_code_page_on_windows() {
        // SAFETY: GetACP takes no arguments and has no caller-owned lifetime.
        let acp = unsafe { windows::Win32::Globalization::GetACP() };
        let mapped = legacy_encoding_for_code_page(acp);
        assert_eq!(super::system_legacy_encoding(), mapped);

        // 0xD6 is a UTF-8 lead byte and 0xD0 starts with the same prefix
        // bits, so these two bytes are never valid UTF-8 together and the
        // code page alone decides the result.
        let bytes = [0xD6, 0xD0];
        let decoded = decode_shell_bytes(&bytes, true);
        match mapped {
            Some(encoding) => {
                assert_eq!(
                    decoded,
                    super::decode_legacy_bytes(encoding, &bytes),
                    "ACP {acp} must drive the fallback"
                );
            }
            None => {
                assert_eq!(
                    decoded,
                    String::from_utf8_lossy(&bytes).into_owned(),
                    "unmapped ACP {acp} must keep the lossy behavior"
                );
            }
        }
    }
}
