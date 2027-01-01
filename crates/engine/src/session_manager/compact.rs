use super::cold_store::{
    COLD_SUFFIX, DocumentReader, MaintenanceLock, Settled, StoredDocument, carry_attributes,
    checked_cold_root, cold_documents, cold_paths, ensure_cold_root, private_dir, publish_guard,
    remove_cold, retire_guard_if_empty, same_content, settle_superseded, staging_file,
    sweep_staging, thaw,
};
use super::metadata_index::{Fingerprint, INDEX_BATCH};
use super::{faults, *};
use chrono::Datelike as _;
use liblzma::stream::{Check, Filters, LzmaOptions, Stream};
use liblzma::write::XzEncoder;
use std::io::{Read, Seek, SeekFrom, Write};
use std::time::{Duration, Instant};

pub const COMPACT_COMMAND: &str = "codewhale sessions compact";
pub const COMPACT_MIN_IDLE_DAYS: u64 = 7;
pub const COMPACT_COMMAND_BUDGET: Duration = Duration::from_secs(30 * 60);
pub const COMPACT_BACKGROUND_BUDGET: Duration = Duration::from_secs(60);
const COLD_XZ_LEVEL: u32 = 1;
const MIN_DICTIONARY: u64 = 64 * 1024;
const MAX_DICTIONARY: u64 = 64 * 1024 * 1024;
const ESTIMATE_BUDGET: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy)]
pub struct CompactOptions {
    pub apply: bool,
    pub min_idle: Duration,
    pub budget: Duration,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct CompactReport {
    pub applied: bool,
    pub eligible: usize,
    pub eligible_bytes: u64,
    pub estimated_bytes: Option<u64>,
    pub changed: usize,
    pub bytes_before: u64,
    pub bytes_after: u64,
    pub in_use: Vec<String>,
    pub failed: Vec<(String, String)>,
    pub unreadable: Vec<(String, String)>,
    pub budget_reached: bool,
    pub stopped: bool,
    pub compacted_total: usize,
}

pub(super) struct Moved {
    pub(super) document: StoredDocument,
    pub(super) metadata: SessionMetadata,
    bytes_before: u64,
}

enum Outcome {
    Moved(Box<Moved>),
    InUse,
    NoLongerEligible,
}

fn encoder<W: Write>(writer: W, length: u64) -> io::Result<XzEncoder<W>> {
    let dictionary = length.clamp(MIN_DICTIONARY, MAX_DICTIONARY);
    let mut options = LzmaOptions::new_preset(COLD_XZ_LEVEL).map_err(io::Error::other)?;
    options.dict_size(u32::try_from(dictionary).unwrap_or(u32::MAX));
    let mut filters = Filters::new();
    filters.lzma2(&options);
    let stream = Stream::new_stream_encoder(&filters, Check::Crc64).map_err(io::Error::other)?;
    Ok(XzEncoder::new_stream(writer, stream))
}

#[derive(Debug)]
struct Stopped;

impl std::fmt::Display for Stopped {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("session maintenance was stopped")
    }
}

impl std::error::Error for Stopped {}

fn was_stopped(error: &io::Error) -> bool {
    error.get_ref().is_some_and(|source| source.is::<Stopped>())
}

fn proceed(stop: &impl Fn() -> bool) -> io::Result<()> {
    if stop() {
        return Err(io::Error::other(Stopped));
    }
    Ok(())
}

struct StoppableReader<'a, R, S> {
    inner: R,
    stop: &'a S,
}

impl<R: Read, S: Fn() -> bool> Read for StoppableReader<'_, R, S> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        proceed(self.stop)?;
        self.inner.read(buffer)
    }
}

impl SessionManager {
    pub fn compact_sessions(
        &self,
        options: &CompactOptions,
        stop: impl Fn() -> bool + Sync,
    ) -> io::Result<CompactReport> {
        let started = Instant::now();
        let catalog = self.scan_session_records_until(|_| !stop(), &stop)?;
        let mut report = CompactReport {
            applied: options.apply,
            ..CompactReport::default()
        };
        if stop() {
            report.stopped = true;
            return Ok(report);
        }
        for (path, error) in &catalog.failures {
            report
                .unreadable
                .push((path.display().to_string(), error.to_string()));
        }
        let mut eligible = Vec::new();
        for (path, metadata) in catalog.records {
            if !self.is_compactable(&path, &metadata, options.min_idle) {
                continue;
            }
            match fs::symlink_metadata(&path) {
                Ok(file) => {
                    report.eligible += 1;
                    report.eligible_bytes = report.eligible_bytes.saturating_add(file.len());
                    eligible.push((metadata.id, path, file.len()));
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => report.failed.push((metadata.id, error.to_string())),
            }
        }
        eligible.sort_by_key(|(_, _, length)| std::cmp::Reverse(*length));
        if !options.apply {
            report.estimated_bytes = estimate(&eligible);
            report.compacted_total = cold_documents(&self.sessions_dir)?.len();
            return Ok(report);
        }
        if eligible.is_empty() {
            report.compacted_total = cold_documents(&self.sessions_dir)?.len();
            return Ok(report);
        }
        let _maintenance = MaintenanceLock::acquire(&self.sessions_dir)?;
        sweep_staging(&self.sessions_dir);
        let mut moved = Vec::new();
        for (id, path, _) in &eligible {
            if stop() {
                report.stopped = true;
                break;
            }
            if started.elapsed() >= options.budget {
                report.budget_reached = true;
                break;
            }
            let outcome = self.with_session_file_lock(id, || {
                self.compact_admitted(id, path, options.min_idle, &stop)
            });
            match outcome {
                Ok(Some(Outcome::Moved(session))) => {
                    report.changed += 1;
                    report.bytes_before = report.bytes_before.saturating_add(session.bytes_before);
                    report.bytes_after = report
                        .bytes_after
                        .saturating_add(session.document.metadata.len());
                    moved.push(*session);
                    if moved.len() >= INDEX_BATCH {
                        self.index_compacted(&moved);
                        moved.clear();
                    }
                }
                Ok(Some(Outcome::InUse)) => report.in_use.push(id.clone()),
                Ok(Some(Outcome::NoLongerEligible) | None) => {}
                Err(error) if was_stopped(&error) => {
                    report.stopped = true;
                    break;
                }
                Err(error) if error.kind() == io::ErrorKind::ResourceBusy => {
                    report.in_use.push(id.clone());
                }
                Err(error) if error.kind() == io::ErrorKind::StorageFull => {
                    report.failed.push((id.clone(), error.to_string()));
                    break;
                }
                Err(error) => report.failed.push((id.clone(), error.to_string())),
            }
        }
        self.index_compacted(&moved);
        report.compacted_total = cold_documents(&self.sessions_dir)?.len();
        Ok(report)
    }

    pub fn restore_compacted_sessions(
        &self,
        apply: bool,
        stop: impl Fn() -> bool,
    ) -> io::Result<CompactReport> {
        let documents = cold_documents(&self.sessions_dir)?;
        let mut report = CompactReport {
            applied: apply,
            eligible: documents.len(),
            eligible_bytes: documents
                .iter()
                .map(|document| document.metadata.len())
                .sum(),
            compacted_total: documents.len(),
            ..CompactReport::default()
        };
        if !apply {
            return Ok(report);
        }
        if checked_cold_root(&self.sessions_dir)?.is_none() {
            return Ok(report);
        }
        let _maintenance = MaintenanceLock::acquire(&self.sessions_dir)?;
        sweep_staging(&self.sessions_dir);
        for document in documents {
            if stop() {
                report.stopped = true;
                break;
            }
            let restored = self.with_session_file_lock(&document.id, || {
                let flat = &document.logical_path;
                match fs::symlink_metadata(flat) {
                    Ok(_) => {
                        if settle_superseded(&self.sessions_dir, flat, &document.path)?
                            == Settled::Cold
                        {
                            thaw(&self.sessions_dir, flat, &document.path)?;
                        }
                    }
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {
                        thaw(&self.sessions_dir, flat, &document.path)?;
                    }
                    Err(error) => return Err(error),
                }
                fs::symlink_metadata(flat).map(|metadata| metadata.len())
            });
            match restored {
                Ok(Some(length)) => {
                    report.changed += 1;
                    report.bytes_before =
                        report.bytes_before.saturating_add(document.metadata.len());
                    report.bytes_after = report.bytes_after.saturating_add(length);
                }
                Ok(None) => {
                    if let Err(error) = remove_cold(&self.sessions_dir, &document.path) {
                        report.failed.push((document.id, error.to_string()));
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::ResourceBusy => {
                    report.in_use.push(document.id);
                }
                Err(error) if error.kind() == io::ErrorKind::StorageFull => {
                    report.failed.push((document.id, error.to_string()));
                    break;
                }
                Err(error) => report.failed.push((document.id, error.to_string())),
            }
        }
        retire_guard_if_empty(&self.sessions_dir)?;
        report.compacted_total = cold_documents(&self.sessions_dir)?.len();
        Ok(report)
    }

    fn is_compactable(&self, path: &Path, metadata: &SessionMetadata, min_idle: Duration) -> bool {
        metadata.archived
            && self
                .validated_session_path(&metadata.id)
                .is_ok_and(|canonical| canonical == path)
            && Utc::now()
                .signed_duration_since(metadata.updated_at)
                .to_std()
                .is_ok_and(|idle| idle >= min_idle)
            && !self.session_has_checkpoint(&metadata.id)
            && self
                .validated_offline_queue_path(&metadata.id)
                .is_ok_and(|queue| !queue.exists())
    }

    fn compact_admitted(
        &self,
        id: &str,
        flat: &Path,
        min_idle: Duration,
        stop: &impl Fn() -> bool,
    ) -> io::Result<Outcome> {
        let mut source = match open_private_read_file(flat) {
            Ok(source) => source,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Outcome::NoLongerEligible);
            }
            Err(error) => return Err(error),
        };
        let attributes = source.metadata()?;
        let before = Fingerprint::of(&attributes);
        let metadata = Self::load_session_metadata(flat)?;
        if metadata.id != id || !self.is_compactable(flat, &metadata, min_idle) {
            return Ok(Outcome::NoLongerEligible);
        }
        if self.runtime_store_in_use(&metadata) {
            return Ok(Outcome::InUse);
        }
        let mut images = std::collections::HashSet::new();
        crate::session_image_prune::scan_reader(
            StoppableReader {
                inner: &mut source,
                stop,
            },
            &mut images,
        )?;
        source.seek(SeekFrom::Start(0))?;

        let mut staged = staging_file(&self.sessions_dir)?;
        let mut reader = StoppableReader {
            inner: &mut source,
            stop,
        };
        let mut writer = encoder(staged.as_file_mut(), attributes.len())?;
        io::copy(&mut reader, &mut writer)?;
        writer.finish()?.flush()?;
        faults::reached("compressed")?;
        proceed(stop)?;
        carry_attributes(&attributes, staged.as_file())?;
        staged.as_file().sync_all()?;
        source.seek(SeekFrom::Start(0))?;
        if !same_content(
            StoppableReader {
                inner: &mut source,
                stop,
            },
            DocumentReader::cold(fs::File::open(staged.path())?),
        )? {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "compressed copy did not match the session; the original was kept",
            ));
        }
        if Fingerprint::of(&fs::symlink_metadata(flat)?) != before {
            return Err(io::Error::new(
                io::ErrorKind::ResourceBusy,
                "session changed while it was compressed; the original was kept",
            ));
        }
        faults::reached("verified")?;
        publish_guard(
            &self.sessions_dir,
            images
                .into_iter()
                .filter_map(|name| String::from_utf8(name).ok())
                .collect(),
        )?;
        faults::reached("guarded")?;
        for stale in cold_paths(&self.sessions_dir, id)? {
            if settle_superseded(&self.sessions_dir, flat, &stale)? == Settled::Cold {
                return Ok(Outcome::NoLongerEligible);
            }
        }
        let mut target = ensure_cold_root(&self.sessions_dir)?;
        let created = metadata.created_at;
        for part in [
            format!("{:04}", created.year().clamp(0, 9999)),
            format!("{:02}", created.month()),
            format!("{:02}", created.day()),
        ] {
            target.push(part);
            private_dir(&target)?;
        }
        let day = target.clone();
        target.push(format!("{id}{COLD_SUFFIX}"));
        staged
            .persist_noclobber(&target)
            .map_err(|error| error.error)?;
        sync_directory(&day);
        faults::reached("published")?;
        fs::remove_file(flat)?;
        sync_directory(&self.sessions_dir);
        faults::reached("removed")?;
        let published = fs::symlink_metadata(&target)?;
        Ok(Outcome::Moved(Box::new(Moved {
            document: StoredDocument {
                id: id.to_owned(),
                path: target,
                logical_path: flat.to_path_buf(),
                cold: true,
                metadata: published,
            },
            metadata,
            bytes_before: attributes.len(),
        })))
    }

    fn runtime_store_in_use(&self, metadata: &SessionMetadata) -> bool {
        metadata.runtime_store.as_ref().is_some_and(|binding| {
            binding.data_dir.is_dir()
                && matches!(
                    binding.try_hold_for_sessions_dir(&self.sessions_dir),
                    Ok(None)
                )
        })
    }
}

fn estimate(eligible: &[(String, PathBuf, u64)]) -> Option<u64> {
    const MAX_SAMPLE: u64 = 8 * 1024 * 1024;
    let total: u64 = eligible.iter().map(|(_, _, length)| length).sum();
    let started = Instant::now();
    let (mut before, mut after) = (0_u64, 0_u64);
    let step = (eligible.len() / 32).max(1);
    for (_, path, length) in eligible
        .iter()
        .step_by(step)
        .filter(|(_, _, length)| *length <= MAX_SAMPLE)
    {
        if started.elapsed() >= ESTIMATE_BUDGET {
            break;
        }
        let Ok(mut source) = open_private_read_file(path) else {
            continue;
        };
        let mut writer = encoder(Vec::new(), *length).ok()?;
        if io::copy(&mut source, &mut writer).is_ok()
            && let Ok(bytes) = writer.finish()
        {
            before += length;
            after += bytes.len() as u64;
        }
    }
    (before > 0).then(|| {
        u64::try_from(u128::from(total) * u128::from(after) / u128::from(before)).unwrap_or(total)
    })
}
