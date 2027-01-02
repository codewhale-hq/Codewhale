use super::{DiffScope, GitReadError, check_cancelled, is_git_metadata_name};
use gix::diff::blob::{
    Algorithm, Diff, InternedInput, UnifiedDiff,
    unified_diff::{ConsumeHunk, DiffLineKind, HunkHeader},
};
use std::fmt::Write;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::AtomicBool;

const MAX_FILE: usize = 256 * 1024;
const MAX_TOTAL: usize = 2 * 1024 * 1024;
const MAX_FILES: usize = 128;

fn unsupported() -> GitReadError {
    GitReadError::Unsupported("diff requires Git's patch renderer".into())
}

fn compatible<T, E>(value: Result<T, E>) -> Result<T, GitReadError> {
    value.map_err(|_| unsupported())
}

pub(super) fn patch(
    repo: &gix::Repository,
    records: &[u8],
    cancel: &AtomicBool,
    scope: DiffScope,
) -> Result<String, GitReadError> {
    check_cancelled(cancel)?;
    let root = repo.workdir().ok_or(GitReadError::NotRepository)?;
    let config = repo.config_snapshot();
    if records.len() > MAX_TOTAL
        || (!records.is_empty() && !records.ends_with(&[0]))
        || [
            "core.abbrev",
            "core.attributesFile",
            "diff.algorithm",
            "diff.context",
            "diff.noprefix",
            "diff.mnemonicPrefix",
            "diff.orderFile",
            "diff.srcPrefix",
            "diff.dstPrefix",
            "diff.interHunkContext",
            "diff.indentHeuristic",
        ]
        .iter()
        .any(|key| config.string(*key).is_some())
        || config
            .string("core.autocrlf")
            .is_some_and(|v| v.as_slice() != b"false")
        || compatible(repo.common_dir().join("info/attributes").try_exists())?
    {
        return Err(unsupported());
    }
    let tree = compatible(repo.head_tree())?;
    let index = compatible(repo.index_or_empty())?;
    let mut paths = std::collections::BTreeMap::new();
    let mut added = false;
    let mut deleted = false;
    for record in records.split(|&b| b == 0).filter(|r| !r.is_empty()) {
        check_cancelled(cancel)?;
        if record.starts_with(b"?? ") {
            continue;
        }
        let [x, y, b' ', name @ ..] = record else {
            return Err(unsupported());
        };
        match (*x, *y) {
            (b'A', b' ' | b'M') => added = true,
            (b'D', b' ') | (b' ' | b'M', b'D') => deleted = true,
            (b'M', b'M' | b' ') | (b' ', b'M') => {}
            _ => return Err(unsupported()),
        }
        let name = compatible(std::str::from_utf8(name))?;
        if (added && deleted)
            || paths.len() >= MAX_FILES
            || name.len() > 4096
            || name.split('/').count() > 128
            || !name
                .bytes()
                .all(|c| c.is_ascii_graphic() && !matches!(c, b'"' | b'\\' | b':'))
            || name
                .split('/')
                .any(|s| matches!(s, "" | "." | "..") || is_git_metadata_name(s.as_ref()))
            || paths.insert(name, (*x, *y)).is_some()
        {
            return Err(unsupported());
        }
    }
    let mut output = String::new();
    let mut remaining = MAX_TOTAL;
    for (path, (x, y)) in paths {
        check_cancelled(cancel)?;
        for parent in Path::new(path).ancestors().skip(1) {
            let attrs = parent.join(".gitattributes");
            let key = gix::path::to_unix_separators_on_windows(compatible(gix::path::into_bstr(
                attrs.as_path(),
            ))?);
            if index.entry_by_path(key.as_ref()).is_some()
                || compatible(root.join(&attrs).try_exists())?
            {
                return Err(unsupported());
            }
        }
        let entry = compatible(tree.lookup_entry_by_path(path))?;
        let mut old = Vec::new();
        let mut old_mode = None;
        if let Some(entry) = entry {
            if x == b'A'
                || !entry.mode().is_blob()
                || compatible(repo.find_header(entry.object_id()))?.size() > MAX_FILE as u64
            {
                return Err(unsupported());
            }
            old_mode = Some(entry.mode().value());
            old = compatible(repo.find_blob(entry.object_id()))?.data.clone();
        } else if x != b'A' {
            return Err(unsupported());
        }
        let mut new = Vec::new();
        let mut new_mode = None;
        if x != b'D' && y != b'D' {
            let entry = index
                .entry_by_path(path.as_bytes().into())
                .ok_or_else(unsupported)?;
            let mode = u16::try_from(entry.mode.bits()).map_err(|_| unsupported())?;
            if !matches!(mode, 0o100644 | 0o100755) {
                return Err(unsupported());
            }
            new_mode = Some(mode);
            if matches!(scope, DiffScope::Staged) {
                if compatible(repo.find_header(entry.id))?.size() > MAX_FILE as u64 {
                    return Err(unsupported());
                }
                new = compatible(repo.find_blob(entry.id))?.data.clone();
            } else {
                use gix::index::entry::Flags;
                if entry
                    .flags
                    .intersects(Flags::ASSUME_VALID | Flags::SKIP_WORKTREE)
                {
                    return Err(unsupported());
                }
                let file = compatible(crate::fs_confined::open_read(root, &root.join(path)))?;
                #[cfg(unix)]
                if config.boolean("core.filemode").unwrap_or(true) {
                    use std::os::unix::fs::PermissionsExt;
                    let executable = compatible(file.metadata())?.permissions().mode() & 0o100 != 0;
                    if executable != (mode == 0o100755) {
                        return Err(unsupported());
                    }
                }
                compatible(file.take(MAX_FILE as u64 + 1).read_to_end(&mut new))?;
            }
        }
        if old.len() > MAX_FILE || new.len() > MAX_FILE || old.contains(&0) || new.contains(&0) {
            return Err(unsupported());
        }
        remaining = remaining
            .checked_sub(old.len() + new.len())
            .ok_or_else(unsupported)?;
        check_cancelled(cancel)?;
        if old == new && old_mode == new_mode {
            continue;
        }
        let id = |data: &[u8], mode: Option<u16>| {
            if mode.is_none() {
                return Ok("0000000".to_owned());
            }
            let hash = compatible(gix::objs::compute_hash(
                repo.object_hash(),
                gix::objs::Kind::Blob,
                data,
            ))?;
            Ok::<_, GitReadError>(hash.to_string()[..7].to_owned())
        };
        let a = id(&old, old_mode)?;
        let b = id(&new, new_mode)?;
        compatible(writeln!(output, "diff --git a/{path} b/{path}"))?;
        match (old_mode, new_mode) {
            (None, Some(m)) => compatible(writeln!(output, "new file mode {m:o}"))?,
            (Some(m), None) => compatible(writeln!(output, "deleted file mode {m:o}"))?,
            (Some(m), Some(n)) if m == n => {}
            _ => return Err(unsupported()),
        }
        compatible(write!(output, "index {a}..{b}"))?;
        if let (Some(m), Some(_)) = (old_mode, new_mode) {
            compatible(write!(output, " {m:o}"))?;
        }
        output.push('\n');
        if old != new {
            let from = old_mode.map_or_else(|| "/dev/null".to_string(), |_| format!("a/{path}"));
            let to = new_mode.map_or_else(|| "/dev/null".to_string(), |_| format!("b/{path}"));
            compatible(writeln!(output, "--- {from}\n+++ {to}"))?;
            let input = InternedInput::new(
                compatible(std::str::from_utf8(&old))?,
                compatible(std::str::from_utf8(&new))?,
            );
            let mut diff = Diff::compute(Algorithm::Myers, &input);
            diff.postprocess_lines(&input);
            check_cancelled(cancel)?;
            compatible(
                UnifiedDiff::new(&diff, &input, Hunks(&mut output), Default::default()).consume(),
            )?;
        }
        if output.len() > MAX_TOTAL {
            return Err(unsupported());
        }
    }
    check_cancelled(cancel)?;
    Ok(output)
}

struct Hunks<'a>(&'a mut String);

impl ConsumeHunk for Hunks<'_> {
    type Out = ();

    fn consume_hunk(
        &mut self,
        header: HunkHeader,
        lines: &[(DiffLineKind, &[u8])],
    ) -> std::io::Result<()> {
        fn range(start: u32, count: u32) -> String {
            match count {
                0 => format!("{},0", start.saturating_sub(1)),
                1 => start.to_string(),
                _ => format!("{start},{count}"),
            }
        }
        writeln!(
            self.0,
            "@@ -{} +{} @@",
            range(header.before_hunk_start, header.before_hunk_len),
            range(header.after_hunk_start, header.after_hunk_len)
        )
        .map_err(std::io::Error::other)?;
        for &(kind, data) in lines {
            self.0.push(kind.to_prefix());
            self.0
                .push_str(std::str::from_utf8(data).map_err(std::io::Error::other)?);
            if !data.ends_with(b"\n") {
                self.0.push_str("\n\\ No newline at end of file\n");
            }
        }
        Ok(())
    }

    fn finish(self) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, process::Command, sync::Arc};

    fn git(root: &Path, args: &[&str]) -> Vec<u8> {
        let output = Command::new("git")
            .current_dir(root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", root.join("nonexistent"))
            .env("GIT_OPTIONAL_LOCKS", "0")
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
            .args(args)
            .output()
            .expect("git");
        assert!(output.status.success(), "{args:?} {output:?}");
        output.stdout
    }

    fn fixture() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("directory");
        let root = dir.path();
        git(root, &["init", "-q"]);
        fs::create_dir(root.join("sub")).expect("mkdir");
        fs::write(root.join("sub/file"), "before\n").expect("base");
        git(root, &["add", "."]);
        git(root, &["commit", "-qm", "initial"]);
        dir
    }

    fn parity(root: &Path) {
        let expected = git(root, &["diff", "--no-ext-diff", "--no-textconv", "HEAD"]);
        let cancel = Arc::new(AtomicBool::new(false));
        let repo = super::super::discover(root, &cancel).expect("repo");
        let records = super::super::status::porcelain(&repo, &cancel).expect("status");
        let actual = patch(&repo, &records, &cancel, DiffScope::Head).expect("patch");
        assert_eq!(actual, String::from_utf8(expected).expect("text"));
    }

    #[test]
    fn patch_matches_head_through_staging_and_working_tree_edits() {
        let dir = fixture();
        let root = dir.path();
        fs::write(root.join("sub/file"), "intermediate\n").expect("stage");
        fs::write(root.join("added"), "new\n").expect("new");
        git(root, &["add", "."]);
        fs::write(root.join("sub/file"), "changed\nno final newline").expect("edit");
        fs::write(root.join("other"), "untracked\n").expect("other");
        fs::write(root.join(".git/index.lock"), "held").expect("lock");
        parity(root);
        assert_eq!(
            fs::read(root.join(".git/index.lock")).expect("lock"),
            b"held"
        );
    }

    #[test]
    fn patch_matches_deletion_and_reverted_staged_change() {
        let dir = fixture();
        let root = dir.path();
        fs::write(root.join("sub/file"), "staged\n").expect("stage");
        git(root, &["add", "."]);
        fs::write(root.join("sub/file"), "before\n").expect("revert");
        parity(root);
        fs::remove_file(root.join("sub/file")).expect("delete");
        parity(root);
    }

    #[test]
    fn patch_declines_unsupported_content_without_partial_results() {
        let dir = fixture();
        let root = dir.path();
        let cancel = AtomicBool::new(false);
        let repo = super::super::discover(root, &cancel).expect("repo");
        let record = b" M sub/file\0";
        for bytes in [vec![0], vec![b'x'; MAX_FILE + 1]] {
            fs::write(root.join("sub/file"), bytes).expect("file");
            assert!(matches!(
                patch(&repo, record, &cancel, DiffScope::Head),
                Err(GitReadError::Unsupported(_))
            ));
        }
        assert!(matches!(
            patch(&repo, record, &AtomicBool::new(true), DiffScope::Head),
            Err(GitReadError::Cancelled)
        ));
        assert!(matches!(
            patch(&repo, b"R  new\0old\0", &cancel, DiffScope::Head),
            Err(GitReadError::Unsupported(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn patch_refuses_symlinked_parent_and_traversal() {
        let dir = fixture();
        let root = dir.path();
        let cancel = AtomicBool::new(false);
        let repo = super::super::discover(root, &cancel).expect("repo");
        let outside = tempfile::tempdir().expect("outside");
        fs::write(outside.path().join("file"), "other").expect("outside file");
        fs::rename(root.join("sub"), root.join("moved")).expect("rename");
        std::os::unix::fs::symlink(outside.path(), root.join("sub")).expect("symlink");
        for record in [&b" M sub/file\0"[..], b" M ../file\0", b" M .git/config\0"] {
            assert!(matches!(
                patch(&repo, record, &cancel, DiffScope::Head),
                Err(GitReadError::Unsupported(_))
            ));
        }
    }
}
