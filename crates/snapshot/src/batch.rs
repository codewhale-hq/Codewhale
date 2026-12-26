use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::Output;

use super::nested::git_command;
use super::repo::{io_other, run_bounded_git};
use super::{SnapshotId, SnapshotRepo};

#[cfg(test)]
thread_local! {
    static GIT_BATCHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

const PATH_ARGS_MAX_BYTES: usize = 16 * 1024;

fn path_arg(rel: &Path) -> io::Result<String> {
    let mut arg = String::new();
    for part in rel.components() {
        if !arg.is_empty() {
            arg.push('/');
        }
        arg.push_str(
            part.as_os_str()
                .to_str()
                .ok_or_else(|| io_other("restore path must be UTF-8"))?,
        );
    }
    Ok(arg)
}

fn arg_chunks(paths: &[String]) -> Vec<Range<usize>> {
    let mut chunks = Vec::new();
    let mut start = 0;
    let mut bytes = 0;
    for (index, path) in paths.iter().enumerate() {
        if index > start && bytes + path.len() > PATH_ARGS_MAX_BYTES {
            chunks.push(start..index);
            start = index;
            bytes = 0;
        }
        bytes += path.len() + 3;
    }
    if start < paths.len() {
        chunks.push(start..paths.len());
    }
    chunks
}

pub(crate) fn regular_file_blob(entry: &[u8]) -> io::Result<String> {
    let line = String::from_utf8_lossy(entry);
    line.strip_prefix("100644 blob ")
        .or_else(|| line.strip_prefix("100755 blob "))
        .and_then(|rest| rest.split('\t').next())
        .filter(|sha| SnapshotId::is_well_formed(sha))
        .map(str::to_string)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "snapshot path is not a regular file",
            )
        })
}

fn holds_a_parent_of_another(paths: &[String]) -> bool {
    let all: HashSet<&str> = paths.iter().map(String::as_str).collect();
    paths.iter().any(|path| {
        path.match_indices('/')
            .any(|(slash, _)| all.contains(&path[..slash]))
    })
}

impl SnapshotRepo {
    fn git_in_work_tree(&self, args: &[&str], paths: &[String]) -> io::Result<Output> {
        #[cfg(test)]
        GIT_BATCHES.with(|count| count.set(count.get() + 1));
        let mut command = git_command(self.git_dir(), self.work_tree())?;
        command
            .current_dir(self.work_tree())
            .args(args)
            .arg("--")
            .args(paths);
        run_bounded_git(&mut command, args.first().copied().unwrap_or("git"))
    }

    pub fn paths_match_snapshots(&self, pairs: &[(&SnapshotId, &Path)]) -> io::Result<Vec<bool>> {
        let in_work = pairs
            .iter()
            .map(|(_, rel)| self.validate_restore_file(rel))
            .collect::<io::Result<Vec<_>>>()?;
        let blobs = self.snapshot_file_blobs(pairs)?;
        let mut hash_indices = Vec::new();
        let mut hash_paths = Vec::new();
        for (index, (_, rel)) in pairs.iter().enumerate() {
            if in_work[index] && blobs[index].is_some() {
                hash_indices.push(index);
                hash_paths.push(path_arg(rel)?);
            }
        }
        let mut matches: Vec<bool> = in_work
            .iter()
            .zip(&blobs)
            .map(|(in_work, blob)| !in_work && blob.is_none())
            .collect();
        let hashes = self.work_tree_blob_ids(&hash_paths)?;
        for (index, hash) in hash_indices.into_iter().zip(hashes) {
            matches[index] = blobs[index].as_deref() == Some(hash.as_str());
        }
        Ok(matches)
    }

    pub fn excluded_paths(&self, paths: &[PathBuf]) -> io::Result<HashSet<PathBuf>> {
        let mut excluded = HashSet::new();
        let args = paths
            .iter()
            .map(|path| path_arg(path))
            .collect::<io::Result<Vec<_>>>()?;
        for chunk in arg_chunks(&args) {
            let any = self.git_in_work_tree(&["check-ignore"], &args[chunk.clone()])?;
            if any.status.code() == Some(1) {
                continue;
            }
            for path in &paths[chunk] {
                if self.path_is_excluded(path)? {
                    excluded.insert(path.clone());
                }
            }
        }
        Ok(excluded)
    }

    pub(crate) fn snapshot_file_blobs(
        &self,
        pairs: &[(&SnapshotId, &Path)],
    ) -> io::Result<Vec<Option<String>>> {
        let mut by_snapshot: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (index, (id, _)) in pairs.iter().enumerate() {
            by_snapshot.entry(id.as_str()).or_default().push(index);
        }
        let mut blobs = vec![None; pairs.len()];
        for (id, indices) in by_snapshot {
            let args = indices
                .iter()
                .map(|index| path_arg(pairs[*index].1))
                .collect::<io::Result<Vec<_>>>()?;
            if holds_a_parent_of_another(&args) {
                for index in indices {
                    let (id, rel) = pairs[index];
                    blobs[index] = self.snapshot_file_blob(id, rel)?;
                }
                continue;
            }
            for chunk in arg_chunks(&args) {
                let listed = self.git_in_work_tree(
                    &[
                        "--literal-pathspecs",
                        "ls-tree",
                        "-z",
                        "--full-tree",
                        "--end-of-options",
                        id,
                    ],
                    &args[chunk.clone()],
                )?;
                if !listed.status.success() {
                    return Err(io_other(format!(
                        "Failed to inspect snapshot file: {}",
                        String::from_utf8_lossy(&listed.stderr).trim()
                    )));
                }
                let mut entries: HashMap<&[u8], &[u8]> = HashMap::new();
                for entry in listed.stdout.split(|byte| *byte == 0) {
                    if let Some(tab) = entry.iter().position(|byte| *byte == b'\t') {
                        entries.insert(&entry[tab + 1..], entry);
                    }
                }
                for position in chunk {
                    if let Some(entry) = entries.get(args[position].as_bytes()) {
                        blobs[indices[position]] = Some(regular_file_blob(entry)?);
                    }
                }
            }
        }
        Ok(blobs)
    }

    pub(crate) fn checkout_snapshot_paths(
        &self,
        id: &SnapshotId,
        paths: &[&Path],
    ) -> io::Result<()> {
        let paths = paths
            .iter()
            .map(|rel| path_arg(rel))
            .collect::<io::Result<Vec<_>>>()?;
        for chunk in arg_chunks(&paths) {
            let checkout = self.git_in_work_tree(
                &["--literal-pathspecs", "checkout", id.as_str()],
                &paths[chunk],
            )?;
            if !checkout.status.success() {
                return Err(io_other(format!(
                    "git checkout failed: {}",
                    String::from_utf8_lossy(&checkout.stderr).trim()
                )));
            }
        }
        Ok(())
    }

    fn work_tree_blob_ids(&self, paths: &[String]) -> io::Result<Vec<String>> {
        let mut ids = Vec::with_capacity(paths.len());
        for chunk in arg_chunks(paths) {
            let expected = ids.len() + chunk.len();
            let hashed = self.git_in_work_tree(&["hash-object"], &paths[chunk])?;
            if !hashed.status.success() {
                return Err(io_other(format!(
                    "git hash-object failed: {}",
                    String::from_utf8_lossy(&hashed.stderr).trim()
                )));
            }
            ids.extend(
                String::from_utf8_lossy(&hashed.stdout)
                    .lines()
                    .map(|line| line.trim().to_string()),
            );
            if ids.len() != expected {
                return Err(io_other("git hash-object returned an unexpected count"));
            }
        }
        Ok(ids)
    }
}

#[cfg(test)]
mod tests;
