use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead as _, BufReader, Read, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};

use codewhale_runtime::artifacts::is_valid_session_id;
use codewhale_runtime::hashing::hex_bytes;
use liblzma::bufread::XzDecoder;
use liblzma::stream::Stream;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tar::EntryType;

use crate::session_export::{
    ARCHIVE_MANIFEST_MEMBER, MAX_ARTIFACT_DEPTH, MAX_ARTIFACT_ENTRIES,
    SESSION_ARCHIVE_FORMAT_VERSION, SESSION_CONTAINER_MEMBER, SESSION_FILE_DIRS,
    SESSION_GOAL_MEMBER, SESSION_RECORD_MEMBER, SessionArchiveMember,
};

const XZ_MEMORY_LIMIT: u64 = 256 << 20;
const MAX_RECORD_BYTES: u64 = 512 << 20;
const MAX_MANIFEST_BYTES: u64 = 64 << 20;
const MAX_FILE_BYTES: u64 = 4 << 30;
const MAX_TOTAL_BYTES: u64 = 16 << 30;
const FREE_EXPANSION_BYTES: u64 = if cfg!(test) { 8 << 20 } else { 512 << 20 };
const MAX_EXPANSION_RATIO: u64 = 1_000;
const MAX_NAME_BYTES: u64 = 4_096;
const MAX_TRAILER_BYTES: usize = 1 << 20;
const MAX_SESSION_ID_CHARS: usize = 128;
const RESERVED_SESSION_IDS: [&str; 3] = ["checkpoints", "latest", "session_boot_owners"];

#[derive(Debug)]
pub enum SessionImportError {
    Rejected(String),
    Conflict { session_id: String },
    Busy { session_id: String },
    Io(io::Error),
}

impl fmt::Display for SessionImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rejected(reason) => f.write_str(reason),
            Self::Conflict { session_id } => write!(
                f,
                "session {session_id} already exists with different content"
            ),
            Self::Busy { session_id } => {
                write!(f, "session {session_id} is open in another window")
            }
            Self::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for SessionImportError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for SessionImportError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

pub(crate) type ImportResult<T> = Result<T, SessionImportError>;

pub(crate) fn rejected<T>(reason: impl Into<String>) -> ImportResult<T> {
    Err(SessionImportError::Rejected(reason.into()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionImportStatus {
    Restored,
    Copied,
    AlreadyExists,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionImportReport {
    pub status: SessionImportStatus,
    pub session_id: String,
    pub source_session_id: String,
    pub title: String,
    pub messages: usize,
    pub files: usize,
    pub file_bytes: u64,
    pub workspace: PathBuf,
    pub workspace_exists: bool,
    pub parent_session_id: Option<String>,
    pub parent_exists: bool,
    pub archive_format_version: u32,
    pub generator_version: String,
    pub checksums_verified: bool,
}

#[derive(Deserialize)]
struct Manifest {
    #[serde(default)]
    generator_version: String,
    session: ManifestSession,
    members: Vec<SessionArchiveMember>,
}

#[derive(Deserialize)]
struct ManifestSession {
    id: String,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct FileDigest {
    pub(crate) bytes: u64,
    pub(crate) sha256: String,
}

pub(crate) struct VerifiedArchive {
    file: File,
    pub(crate) session_id: String,
    pub(crate) generator_version: String,
    pub(crate) checksums_verified: bool,
    pub(crate) session_json: Vec<u8>,
    pub(crate) container_json: Vec<u8>,
    pub(crate) goal_json: Option<Vec<u8>>,
    pub(crate) files: BTreeMap<String, FileDigest>,
}

impl VerifiedArchive {
    pub(crate) fn open(path: &Path) -> ImportResult<Self> {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound
                        | io::ErrorKind::PermissionDenied
                        | io::ErrorKind::NotADirectory
                ) =>
            {
                return rejected(error.to_string());
            }
            Err(error) => return Err(error.into()),
        };
        if !file.metadata()?.is_file() {
            return rejected("it is not a regular file");
        }
        let mut digests = BTreeMap::new();
        let mut records: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        let mut unexpected = None;
        walk(&file, |name, size, reader| {
            if digests.contains_key(name) {
                return rejected(format!("it contains {name} more than once"));
            }
            let limit = check_member(name, size)?;
            let digest = if is_session_file(name) {
                copy_hashed(reader, &mut io::sink())
            } else if limit == MAX_FILE_BYTES {
                unexpected.get_or_insert_with(|| name.to_string());
                copy_hashed(reader, &mut io::sink())
            } else {
                let mut bytes = Vec::new();
                let digest = copy_hashed(reader, &mut bytes);
                records.insert(name.to_string(), bytes);
                digest
            }
            .or_else(damaged)?;
            if digest.bytes != size {
                return rejected(format!("{name} is cut short"));
            }
            digests.insert(name.to_string(), digest);
            Ok(())
        })?;

        let manifest = parse_manifest(records.remove(ARCHIVE_MANIFEST_MEMBER))?;
        if let Some(name) = unexpected {
            return rejected(format!("it contains an unexpected file, {name}"));
        }
        digests.remove(ARCHIVE_MANIFEST_MEMBER);
        let checksums_verified = check_members(&manifest.members, &digests)?;
        let session_id = manifest.session.id;
        if !restorable_session_id(&session_id) {
            return rejected("its session id is not valid");
        }
        let mut required = |name: &str| {
            digests.remove(name);
            records
                .remove(name)
                .ok_or_else(|| SessionImportError::Rejected(format!("{name} is missing")))
        };
        let session_json = required(SESSION_RECORD_MEMBER)?;
        let container_json = required(SESSION_CONTAINER_MEMBER)?;
        let goal_json = required(SESSION_GOAL_MEMBER).ok();
        Ok(Self {
            file,
            session_id,
            generator_version: manifest.generator_version,
            checksums_verified,
            session_json,
            container_json,
            goal_json,
            files: digests,
        })
    }

    pub(crate) fn file_bytes(&self) -> u64 {
        self.files.values().map(|digest| digest.bytes).sum()
    }

    pub(crate) fn extract_files(&self, root: &Path) -> ImportResult<()> {
        if self.files.is_empty() {
            return Ok(());
        }
        let mut written = 0;
        walk(&self.file, |name, _, reader| {
            let Some(expected) = self.files.get(name) else {
                return Ok(());
            };
            let target = root.join(name);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).or_else(|error| clashing(name, error))?;
            }
            let mut file = create_private_file(&target).or_else(|error| clashing(name, error))?;
            if copy_hashed(reader, &mut file)? != *expected {
                return rejected("it changed while it was being imported");
            }
            file.sync_all()?;
            written += 1;
            Ok(())
        })?;
        if written == self.files.len() {
            Ok(())
        } else {
            rejected("it changed while it was being imported")
        }
    }
}

pub(crate) fn create_private_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(path)
}

pub(crate) fn digest_reader(reader: &mut impl Read) -> io::Result<FileDigest> {
    copy_hashed(reader, &mut io::sink())
}

fn copy_hashed(
    reader: &mut (impl Read + ?Sized),
    writer: &mut impl io::Write,
) -> io::Result<FileDigest> {
    let mut digest = Sha256::new();
    let mut bytes = 0;
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        let count = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        digest.update(&buffer[..count]);
        writer.write_all(&buffer[..count])?;
        bytes += count as u64;
    }
    writer.flush()?;
    Ok(FileDigest {
        bytes,
        sha256: hex_bytes(digest.finalize()),
    })
}

fn is_session_file(name: &str) -> bool {
    name.split_once('/')
        .is_some_and(|(dir, _)| SESSION_FILE_DIRS.contains(&dir))
}

fn parse_manifest(bytes: Option<Vec<u8>>) -> ImportResult<Manifest> {
    let Some(bytes) = bytes else {
        return rejected(format!("{ARCHIVE_MANIFEST_MEMBER} is missing"));
    };
    let unreadable =
        |error| SessionImportError::Rejected(format!("its manifest is not readable: {error}"));
    let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(unreadable)?;
    match value
        .get("archive_format_version")
        .and_then(serde_json::Value::as_u64)
    {
        Some(version) if version == u64::from(SESSION_ARCHIVE_FORMAT_VERSION) => {}
        Some(version) if version > u64::from(SESSION_ARCHIVE_FORMAT_VERSION) => {
            return rejected(format!(
                "it uses archive format {version}, and this Codewhale reads up to {SESSION_ARCHIVE_FORMAT_VERSION}; update Codewhale"
            ));
        }
        _ => return rejected("its manifest has no supported format version"),
    }
    serde_json::from_value(value).map_err(unreadable)
}

fn check_members(
    listed: &[SessionArchiveMember],
    actual: &BTreeMap<String, FileDigest>,
) -> ImportResult<bool> {
    let mut seen = std::collections::BTreeSet::new();
    for member in listed {
        if !seen.insert(member.name.as_str()) {
            return rejected(format!("its manifest lists {} more than once", member.name));
        }
        let Some(digest) = actual.get(&member.name) else {
            return rejected(format!("{} is listed but missing", member.name));
        };
        if digest.bytes != member.bytes {
            return rejected(format!("{} does not have its recorded size", member.name));
        }
        if let Some(sha256) = &member.sha256
            && !sha256.eq_ignore_ascii_case(&digest.sha256)
        {
            return rejected(format!("{} does not match its checksum", member.name));
        }
    }
    if let Some(name) = actual.keys().find(|name| !seen.contains(name.as_str())) {
        return rejected(format!("{name} is not listed in its manifest"));
    }
    let with_checksum = listed.iter().filter(|m| m.sha256.is_some()).count();
    if with_checksum != 0 && with_checksum != listed.len() {
        return rejected("its manifest has checksums for only some files");
    }
    Ok(with_checksum != 0)
}

fn clashing<T>(name: &str, error: io::Error) -> ImportResult<T> {
    if matches!(
        error.kind(),
        io::ErrorKind::AlreadyExists
            | io::ErrorKind::NotADirectory
            | io::ErrorKind::IsADirectory
            | io::ErrorKind::InvalidFilename
    ) {
        return rejected(format!("{name} cannot be stored next to its other files"));
    }
    Err(error.into())
}

fn damaged<T>(error: io::Error) -> ImportResult<T> {
    if error.raw_os_error().is_some() {
        return Err(error.into());
    }
    if let Some(limit) = error.get_ref().and_then(|e| e.downcast_ref::<TooLarge>()) {
        return rejected(limit.to_string());
    }
    rejected(format!(
        "it is damaged or is not a Codewhale session archive: {error}"
    ))
}

#[derive(Debug)]
struct TooLarge;

impl fmt::Display for TooLarge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("it expands to far more data than a session archive should hold")
    }
}

impl std::error::Error for TooLarge {}

struct Bounded<R> {
    inner: R,
    left: u64,
}

impl<R: Read> Read for Bounded<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.inner.read(buffer)?;
        match self.left.checked_sub(count as u64) {
            Some(left) => self.left = left,
            None => return Err(io::Error::other(TooLarge)),
        }
        Ok(count)
    }
}

fn walk(
    mut file: &File,
    mut visit: impl FnMut(&str, u64, &mut dyn Read) -> ImportResult<()>,
) -> ImportResult<()> {
    file.seek(SeekFrom::Start(0))?;
    let limit = expansion_limit(file.metadata()?.len());
    let stream = Stream::new_stream_decoder(XZ_MEMORY_LIMIT, 0)
        .map_err(|error| SessionImportError::Io(io::Error::other(error)))?;
    let mut archive = tar::Archive::new(Bounded {
        inner: XzDecoder::new_stream(BufReader::new(file), stream),
        left: limit,
    });
    let mut long_name: Option<String> = None;
    let mut entries = 0;
    for entry in archive.entries().or_else(damaged)?.raw(true) {
        let mut entry = entry.or_else(damaged)?;
        entries += 1;
        if entries > 2 * MAX_ARTIFACT_ENTRIES + 16 {
            return rejected("it contains too many files");
        }
        let size = entry.header().entry_size().or_else(damaged)?;
        match entry.header().entry_type() {
            EntryType::GNULongName if long_name.is_none() && size <= MAX_NAME_BYTES => {
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).or_else(damaged)?;
                while bytes.last() == Some(&0) {
                    bytes.pop();
                }
                long_name = Some(utf8_name(bytes)?);
            }
            EntryType::Regular => {
                let name = match long_name.take() {
                    Some(name) => name,
                    None => utf8_name(entry.path_bytes().into_owned())?,
                };
                check_name(&name)?;
                visit(&name, size, &mut entry)?;
            }
            _ => {
                return rejected(
                    "it contains a link, folder or special entry, which exports never do",
                );
            }
        }
    }
    if long_name.is_some() {
        return rejected("it ends in the middle of a file");
    }
    finish(archive.into_inner())
}

fn finish(mut rest: Bounded<XzDecoder<BufReader<&File>>>) -> ImportResult<()> {
    let mut buffer = [0_u8; 8 * 1024];
    let mut trailer = 0;
    loop {
        let count = rest.read(&mut buffer).or_else(damaged)?;
        if count == 0 {
            break;
        }
        trailer += count;
        if trailer > MAX_TRAILER_BYTES || buffer[..count].iter().any(|byte| *byte != 0) {
            return rejected("it has unexpected data after its last file");
        }
    }
    if rest.inner.into_inner().fill_buf()?.is_empty() {
        Ok(())
    } else {
        rejected("it has unexpected data after its last file")
    }
}

fn utf8_name(bytes: Vec<u8>) -> ImportResult<String> {
    String::from_utf8(bytes)
        .or_else(|_| rejected("it contains a file name that is not valid UTF-8"))
}

pub(crate) fn restorable_session_id(id: &str) -> bool {
    is_valid_session_id(id)
        && id.len() <= MAX_SESSION_ID_CHARS
        && id != "-"
        && !id.starts_with("--")
        && !RESERVED_SESSION_IDS
            .iter()
            .any(|reserved| id.eq_ignore_ascii_case(reserved))
}

pub(crate) fn expansion_limit(archive_bytes: u64) -> u64 {
    archive_bytes
        .saturating_mul(MAX_EXPANSION_RATIO)
        .clamp(FREE_EXPANSION_BYTES, MAX_TOTAL_BYTES)
}

pub(crate) fn check_member(name: &str, size: u64) -> ImportResult<u64> {
    let limit = match name {
        SESSION_RECORD_MEMBER | SESSION_CONTAINER_MEMBER => MAX_RECORD_BYTES,
        ARCHIVE_MANIFEST_MEMBER | SESSION_GOAL_MEMBER => MAX_MANIFEST_BYTES,
        _ => MAX_FILE_BYTES,
    };
    if size > limit {
        return rejected(format!("{name} is larger than the {limit}-byte limit"));
    }
    Ok(limit)
}

pub(crate) fn check_name(name: &str) -> ImportResult<()> {
    let parts: Vec<&str> = name.split('/').collect();
    let safe = (name.len() as u64) < MAX_NAME_BYTES
        && parts.len() <= MAX_ARTIFACT_DEPTH + 2
        && parts.iter().all(|part| {
            !part.is_empty()
                && *part != "."
                && *part != ".."
                && !part.contains(|c: char| matches!(c, '\\' | ':') || c.is_control())
        });
    if safe {
        Ok(())
    } else {
        rejected(format!("it contains an unsafe path, {name:?}"))
    }
}
