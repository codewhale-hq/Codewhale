use super::*;

pub(super) fn write_queue(path: &Path, queue: &VecDeque<String>) -> Result<()> {
    let payload = serde_json::to_string_pretty(&QueueFile {
        queue: queue.iter().cloned().collect(),
    })?;
    if fs::read(path).is_ok_and(|bytes| bytes == payload.as_bytes()) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create directory {}", parent.display()))?;
    }
    codewhale_util::utils::write_atomic(path, payload.as_bytes())
        .with_context(|| format!("Failed to write {}", path.display()))
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::fs::{self, File, FileTimes};
    use std::path::Path;
    use std::time::{Duration, SystemTime};

    use super::write_queue;

    fn queue(ids: &[&str]) -> VecDeque<String> {
        ids.iter().map(ToString::to_string).collect()
    }

    fn backdate(path: &Path) -> SystemTime {
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(86_400);
        File::options()
            .write(true)
            .open(path)
            .expect("open for set_times")
            .set_times(FileTimes::new().set_modified(old))
            .expect("backdate");
        old
    }

    fn modified(path: &Path) -> SystemTime {
        fs::metadata(path)
            .expect("metadata")
            .modified()
            .expect("mtime")
    }

    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .expect("read_dir")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    }

    #[test]
    fn unchanged_queue_is_not_rewritten() {
        let root = tempfile::tempdir().expect("tempdir");
        let path = root.path().join("queue.json");
        write_queue(&path, &queue(&["task_a", "task_b"])).expect("first write");
        let old = backdate(&path);
        #[cfg(unix)]
        let inode_before = {
            use std::os::unix::fs::MetadataExt;
            fs::metadata(&path).expect("metadata").ino()
        };

        write_queue(&path, &queue(&["task_a", "task_b"])).expect("second write");

        assert_eq!(
            modified(&path),
            old,
            "an identical queue must not touch the file"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(
                fs::metadata(&path).expect("metadata").ino(),
                inode_before,
                "an identical queue must not replace the file"
            );
        }
        assert_eq!(
            entries(root.path()),
            ["queue.json"],
            "no temp file may be left behind"
        );
    }

    #[test]
    fn changed_queue_is_rewritten() {
        let root = tempfile::tempdir().expect("tempdir");
        let path = root.path().join("queue.json");
        write_queue(&path, &queue(&["task_a"])).expect("first write");
        let old = backdate(&path);

        write_queue(&path, &queue(&["task_a", "task_b"])).expect("second write");

        assert_eq!(
            fs::read_to_string(&path).expect("read"),
            "{\n  \"queue\": [\n    \"task_a\",\n    \"task_b\"\n  ]\n}"
        );
        assert!(
            modified(&path) > old,
            "a changed queue must replace the file"
        );
        assert_eq!(entries(root.path()), ["queue.json"]);
    }

    #[test]
    fn missing_file_and_its_directory_are_created() {
        let root = tempfile::tempdir().expect("tempdir");
        let path = root.path().join("state").join("queue.json");

        write_queue(&path, &queue(&[])).expect("write");

        assert_eq!(
            fs::read_to_string(&path).expect("read"),
            "{\n  \"queue\": []\n}"
        );
    }

    #[test]
    fn any_other_content_is_rewritten() {
        let root = tempfile::tempdir().expect("tempdir");
        let path = root.path().join("queue.json");
        for stale in [
            "{\"queue\":[]}\n",
            "not json",
            "{\n  \"queue\": [\n    \"task_a\"\n  ]\n}",
        ] {
            fs::write(&path, stale).expect("seed stale file");

            write_queue(&path, &queue(&[])).expect("write");

            assert_eq!(
                fs::read_to_string(&path).expect("read"),
                "{\n  \"queue\": []\n}",
                "stale {stale:?} must be rewritten"
            );
        }
    }

    #[test]
    fn a_directory_at_the_path_still_fails() {
        let root = tempfile::tempdir().expect("tempdir");
        let path = root.path().join("queue.json");
        fs::create_dir(&path).expect("mkdir");

        assert!(write_queue(&path, &queue(&[])).is_err());

        assert!(path.is_dir(), "the directory must survive");
        assert_eq!(entries(root.path()), ["queue.json"]);
    }
}
