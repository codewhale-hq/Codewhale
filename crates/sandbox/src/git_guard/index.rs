use super::settings::{Stamp, stamp_through};
use super::{Path, PathBuf, read_limited, says_gone};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::io::ErrorKind;
use std::ops::Range;
use std::path::Component;

const INDEX_LIMIT: u64 = 64 * 1024 * 1024;
const NAME_LIMIT: usize = 4096;
const NESTED_LIMIT: usize = 512;
const SHARED_LIMIT: usize = 4;

#[derive(Debug)]
pub(super) struct Recorded {
    pub(super) work_trees: BTreeSet<PathBuf>,
    pub(super) is_partial: bool,
    read: BTreeMap<PathBuf, Option<Stamp>>,
}

impl Recorded {
    pub(super) fn is_current(&self) -> bool {
        self.read.iter().all(|(path, stamp)| {
            Stamp::of(path) == *stamp && !stamp.is_some_and(|stamp| stamp.is_recent())
        })
    }
}

#[derive(Debug, Default)]
pub(super) struct Listed {
    pub(super) repositories: Vec<PathBuf>,
    pub(super) is_partial: bool,
    replaced: Vec<u64>,
    end: Option<usize>,
}

/// Folders that the repository's index records as repositories of their own.
/// `None` when there is an index that cannot be read now.
pub(super) fn nested_work_trees(work_tree: &Path, git_dir: &Path) -> Option<Recorded> {
    let path = git_dir.join("index");
    let mut read = BTreeMap::new();
    stamp_through(&mut read, &path);
    let index = contents(&path)?;
    let mut object_ids: Vec<usize> = [20, 32]
        .into_iter()
        .filter(|object_id| is_whole(&index, *object_id))
        .collect();
    if object_ids.is_empty() {
        object_ids = vec![20, 32];
    }
    let mut found = Vec::new();
    let mut is_partial = false;
    for object_id in object_ids {
        let listed = index_repositories(&index, object_id, &[]);
        is_partial |= listed.is_partial;
        let mut starts: Vec<usize> = listed.end.into_iter().collect();
        starts.extend(stated_end(&index, object_id).filter(|end| listed.end != Some(*end)));
        found.extend(listed.repositories);
        let mut shared = BTreeSet::new();
        for (signature, data) in starts
            .into_iter()
            .flat_map(|start| extensions(&index, start, object_id))
        {
            if signature == b"IEOT" {
                let blocks = block_repositories(&index, data, object_id);
                is_partial |= blocks.is_partial;
                found.extend(blocks.repositories);
                continue;
            }
            let Some((base, bitmaps)) = data.split_at_checked(object_id) else {
                continue;
            };
            if signature != b"link" || base.iter().all(|byte| *byte == 0) {
                continue;
            }
            let mut name = String::from("sharedindex.");
            for byte in base {
                let _ = write!(name, "{byte:02x}");
            }
            if shared.len() >= SHARED_LIMIT || !shared.insert(name.clone()) {
                continue;
            }
            let path = git_dir.join(name);
            stamp_through(&mut read, &path);
            let replaced = replaced_positions(bitmaps, &listed.replaced);
            let base = index_repositories(&contents(&path)?, object_id, &replaced);
            is_partial |= base.is_partial;
            found.extend(base.repositories);
        }
    }
    let work_trees = found
        .into_iter()
        .filter(|path| {
            path.components()
                .all(|part| matches!(part, Component::Normal(_)))
        })
        .map(|path| work_tree.join(path))
        .collect();
    Some(Recorded {
        work_trees,
        is_partial,
        read,
    })
}

/// The extensions that start at `at`, as far as their stated sizes lead.
fn extensions(index: &[u8], mut at: usize, object_id: usize) -> Vec<(&[u8], &[u8])> {
    let mut found = Vec::new();
    let Some(end) = index.len().checked_sub(object_id) else {
        return found;
    };
    while at.checked_add(8).is_some_and(|data| data <= end) {
        let Some(next) = word(index, at + 4)
            .and_then(|size| usize::try_from(size).ok())
            .and_then(|size| (at + 8).checked_add(size))
        else {
            break;
        };
        let (Some(signature), Some(data)) = (index.get(at..at + 4), index.get(at + 8..next)) else {
            break;
        };
        found.push((signature, data));
        at = next;
    }
    found
}

/// Whether the entries and extensions fill the file up to its checksum, as
/// they do only when read with the repository's own object size.
fn is_whole(index: &[u8], object_id: usize) -> bool {
    let Some(mut at) = index_repositories(index, object_id, &[]).end else {
        return false;
    };
    for (_, data) in extensions(index, at, object_id) {
        at += 8 + data.len();
    }
    at.checked_add(object_id) == Some(index.len())
}

/// Where the index itself says its entries stop. Git reading with several
/// threads goes by this rather than by the entries.
fn stated_end(index: &[u8], object_id: usize) -> Option<usize> {
    let at = index.len().checked_sub(2 * object_id + 12)?;
    let size = usize::try_from(word(index, at + 4)?).ok()?;
    if index.get(at..at + 4)? != b"EOIE" || size != object_id + 4 {
        return None;
    }
    usize::try_from(word(index, at + 8)?).ok()
}

/// The repositories in the blocks that Git's threads are told to read.
fn block_repositories(index: &[u8], data: &[u8], object_id: usize) -> Listed {
    let mut found = Listed::default();
    let (Some(version), Some(count)) = (word(index, 4), word(index, 8)) else {
        return found;
    };
    let mut position = 0_u64;
    let mut at = 4;
    while let (Some(offset), Some(entries)) = (word(data, at), word(data, at + 4)) {
        at += 8;
        let entries = u64::from(entries).min(u64::from(count).saturating_sub(position));
        if entries == 0 {
            break;
        }
        let Ok(offset) = usize::try_from(offset) else {
            break;
        };
        let block = entries_from(
            index,
            offset,
            version,
            position..position + entries,
            object_id,
            &[],
        );
        found.repositories.extend(block.repositories);
        found.repositories.truncate(NESTED_LIMIT);
        found.is_partial |= block.is_partial;
        position += entries;
    }
    found
}

fn contents(path: &Path) -> Option<Vec<u8>> {
    match read_limited(path, INDEX_LIMIT) {
        Ok(bytes) => Some(bytes),
        Err(error) if says_gone(&error) || error.kind() == ErrorKind::InvalidData => {
            Some(Vec::new())
        }
        Err(_) => None,
    }
}

fn word(bytes: &[u8], at: usize) -> Option<u32> {
    bytes
        .get(at..at.checked_add(4)?)
        .and_then(|bytes| bytes.try_into().ok())
        .map(u32::from_be_bytes)
}

pub(super) fn index_repositories(index: &[u8], object_id: usize, also: &[u64]) -> Listed {
    if index.get(..4) != Some(b"DIRC".as_slice()) {
        return Listed::default();
    }
    let (Some(version), Some(count)) = (word(index, 4), word(index, 8)) else {
        return Listed::default();
    };
    entries_from(index, 12, version, 0..u64::from(count), object_id, also)
}

fn entries_from(
    index: &[u8],
    mut at: usize,
    version: u32,
    positions: Range<u64>,
    object_id: usize,
    also: &[u64],
) -> Listed {
    const MODE_AT: usize = 24;
    const STAT_BYTES: usize = 40;
    const LONG_NAME: usize = 0x0fff;
    let mut listed = Listed {
        is_partial: true,
        ..Listed::default()
    };
    let mut is_partial = false;
    let mut name: Vec<u8> = Vec::new();
    let mut name_length = 0_usize;
    for position in positions {
        let Some(mode) = word(index, at + MODE_AT) else {
            return listed;
        };
        let flags_at = at + STAT_BYTES + object_id;
        let Some(flags) = index.get(flags_at..flags_at + 2) else {
            return listed;
        };
        let extended = flags[0] & 0x40 != 0;
        let stated = usize::from(u16::from_be_bytes([flags[0], flags[1]])) & LONG_NAME;
        let mut name_at = flags_at + if extended { 4 } else { 2 };
        if version >= 4 {
            let Some((strip, next)) = prefix_strip(index, name_at) else {
                return listed;
            };
            name_at = next;
            name_length = name_length.saturating_sub(strip);
        } else {
            name_length = 0;
        }
        name.truncate(name_length);
        let length = if stated < LONG_NAME {
            stated.checked_sub(name_length)
        } else {
            index
                .get(name_at..)
                .and_then(|rest| rest.iter().position(|byte| *byte == 0))
        };
        let Some((length, suffix)) = length.and_then(|length| {
            let suffix = index.get(name_at..name_at.checked_add(length)?)?;
            Some((length, suffix))
        }) else {
            return listed;
        };
        let end = name_at + length;
        let room = NAME_LIMIT.saturating_sub(name.len());
        name.extend_from_slice(&suffix[..length.min(room)]);
        name_length = name_length.saturating_add(length);
        is_partial |= index.get(end) != Some(&0) || name_length > NAME_LIMIT;
        let is_repository = mode & 0o170_000 == 0o160_000;
        if name_length == 0 {
            if is_repository && listed.replaced.len() < NESTED_LIMIT {
                listed.replaced.push(position);
            }
        } else if name_length <= NAME_LIMIT
            && (is_repository || also.binary_search(&position).is_ok())
            && listed.repositories.len() < NESTED_LIMIT
        {
            listed.repositories.push(path_from(&name));
        }
        at = if version >= 4 {
            end + 1
        } else {
            at + ((end - at + 8) & !7)
        };
    }
    listed.is_partial = is_partial;
    listed.end = Some(at);
    listed
}

fn bitmap(data: &[u8]) -> Option<(&[u8], &[u8])> {
    let length = usize::try_from(word(data, 4)?)
        .ok()?
        .checked_mul(8)?
        .checked_add(8)?;
    Some((data.get(8..length)?, data.get(length.checked_add(4)?..)?))
}

fn replaced_positions(bitmaps: &[u8], ordinals: &[u64]) -> Vec<u64> {
    let mut found = Vec::new();
    let Some((words, _)) = bitmap(bitmaps).and_then(|(_, rest)| bitmap(rest)) else {
        return found;
    };
    let (words, _) = words.as_chunks::<8>();
    let mut words = words.iter().copied().map(u64::from_be_bytes);
    let (mut position, mut ordinal) = (0_u64, 0_u64);
    while found.len() < ordinals.len()
        && let Some(marker) = words.next()
    {
        let run = ((marker >> 1) & u64::from(u32::MAX)) * 64;
        if marker & 1 != 0 {
            while let Some(&next) = ordinals.get(found.len())
                && next < ordinal + run
            {
                found.push(position + (next - ordinal));
            }
            ordinal += run;
        }
        position += run;
        let literals = usize::try_from(marker >> 33).unwrap_or(usize::MAX);
        for mut literal in words.by_ref().take(literals) {
            while literal != 0 {
                if ordinals.get(found.len()) == Some(&ordinal) {
                    found.push(position + u64::from(literal.trailing_zeros()));
                }
                ordinal += 1;
                literal &= literal - 1;
            }
            position += 64;
        }
    }
    found
}

fn path_from(name: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    PathBuf::from(std::ffi::OsStr::from_bytes(name))
}

fn prefix_strip(index: &[u8], mut at: usize) -> Option<(usize, usize)> {
    let mut byte = *index.get(at)?;
    at += 1;
    let mut value = usize::from(byte & 0x7f);
    while byte & 0x80 != 0 {
        byte = *index.get(at)?;
        at += 1;
        value = value.checked_add(1)?.checked_mul(128)? + usize::from(byte & 0x7f);
    }
    Some((value, at))
}
