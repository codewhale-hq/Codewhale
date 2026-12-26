use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

const SETTLED_MTIME_AGE: Duration = Duration::from_secs(2);

type FanOutSizes = HashMap<PathBuf, (SystemTime, u64)>;

const FULL_SCAN_INTERVAL: u8 = 32;
#[derive(Default)]
struct StoreSizes {
    scans: u8,
    entries: FanOutSizes,
}

fn entries(path: &Path) -> io::Result<std::fs::ReadDir> {
    std::fs::read_dir(path)
}

fn known_sizes() -> &'static Mutex<HashMap<PathBuf, StoreSizes>> {
    static KNOWN: OnceLock<Mutex<HashMap<PathBuf, StoreSizes>>> = OnceLock::new();
    KNOWN.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn store_size_bytes(git_dir: &Path) -> io::Result<u64> {
    store_size_bytes_at(git_dir, SystemTime::now())
}

fn store_size_bytes_at(git_dir: &Path, now: SystemTime) -> io::Result<u64> {
    let mut known = known_sizes()
        .lock()
        .ok()
        .and_then(|mut sizes| sizes.remove(git_dir))
        .unwrap_or_default();
    if known.scans >= FULL_SCAN_INTERVAL {
        known = StoreSizes::default();
    }
    let objects = git_dir.join("objects");
    let mut settled = FanOutSizes::new();
    let mut total: u64 = 0;
    for entry in entries(git_dir)? {
        let entry = entry?;
        if entry.path() != objects {
            total = total.saturating_add(entry_size_bytes(&entry)?);
            continue;
        }
        for entry in entries(&objects)? {
            let entry = entry?;
            if !is_fan_out_dir(&entry)? {
                total = total.saturating_add(entry_size_bytes(&entry)?);
                continue;
            }
            let path = entry.path();
            let modified = fan_out_modified(&entry)?;
            let size = match known.entries.get(&path) {
                Some((at, size)) if *at == modified => *size,
                _ => dir_size_bytes(&path)?,
            };
            total = total.saturating_add(size);
            if now
                .duration_since(modified)
                .is_ok_and(|age| age >= SETTLED_MTIME_AGE)
            {
                settled.insert(path, (modified, size));
            }
        }
    }
    if let Ok(mut sizes) = known_sizes().lock() {
        sizes.insert(
            git_dir.to_path_buf(),
            StoreSizes {
                scans: known.scans + 1,
                entries: settled,
            },
        );
    }
    Ok(total)
}

pub(crate) fn forget_store_size(git_dir: &Path) {
    if let Ok(mut sizes) = known_sizes().lock() {
        sizes.remove(git_dir);
    }
}

#[cfg(windows)]
fn fan_out_modified(entry: &std::fs::DirEntry) -> io::Result<SystemTime> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x02000000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x00200000;
    let metadata = std::fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(entry.path())?
        .metadata()?;
    if !metadata.is_dir() {
        return Err(io::Error::other(
            "snapshot object directory changed during scan",
        ));
    }
    metadata.modified()
}

#[cfg(not(windows))]
fn fan_out_modified(entry: &std::fs::DirEntry) -> io::Result<SystemTime> {
    entry.metadata()?.modified()
}

fn is_fan_out_dir(entry: &std::fs::DirEntry) -> io::Result<bool> {
    let name = entry.file_name();
    let name = name.as_encoded_bytes();
    Ok(name.len() == 2 && name.iter().all(u8::is_ascii_hexdigit) && entry.file_type()?.is_dir())
}

fn entry_size_bytes(entry: &std::fs::DirEntry) -> io::Result<u64> {
    let ft = entry.file_type()?;
    if ft.is_dir() {
        return dir_size_bytes(&entry.path());
    }
    if ft.is_file() {
        #[cfg(test)]
        tests::FILES_MEASURED.set(tests::FILES_MEASURED.get() + 1);
        return Ok(entry.metadata().map(|m| m.len()).unwrap_or(0));
    }
    Ok(0)
}

/// Recursively compute the total size of a directory in bytes.
fn dir_size_bytes(dir: &Path) -> io::Result<u64> {
    let mut total: u64 = 0;
    for entry in entries(dir)? {
        total = total.saturating_add(entry_size_bytes(&entry?)?);
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    thread_local! {
        pub(super) static FILES_MEASURED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    fn write_object(git_dir: &Path, fan_out: &str, name: &str, bytes: usize) {
        let dir = git_dir.join("objects").join(fan_out);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(name), vec![0u8; bytes]).unwrap();
    }

    fn measure_later(git_dir: &Path) -> (u64, usize) {
        FILES_MEASURED.set(0);
        let later = SystemTime::now() + SETTLED_MTIME_AGE * 2;
        let size = store_size_bytes_at(git_dir, later).expect("store size");
        (size, FILES_MEASURED.get())
    }

    #[test]
    fn dir_size_bytes_measures_directory_bytes() {
        let tmp = tempdir().unwrap();
        let dir = tmp.path().join("sizedir");
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        // 3 bytes per file.
        std::fs::write(dir.join("a.txt"), b"abc").unwrap();
        std::fs::write(dir.join("sub/b.txt"), b"xyz").unwrap();

        let size = dir_size_bytes(&dir).expect("dir_size_bytes");
        assert_eq!(size, 6, "two 3-byte files should measure 6 bytes");

        // Write 2 MB of data.
        let big = dir.join("big.bin");
        std::fs::write(&big, vec![0u8; 2 * 1024 * 1024]).unwrap();
        let size = dir_size_bytes(&dir).expect("dir_size_bytes after big write");
        assert_eq!(
            size,
            2 * 1024 * 1024 + 6,
            "expected 2 MB + 6 bytes after writing a 2 MB file"
        );
    }

    #[test]
    fn a_second_measure_reads_only_the_changed_object_directories() {
        let tmp = tempdir().unwrap();
        let git_dir = tmp.path().join(".git");
        for name in 0..20 {
            write_object(&git_dir, "0a", &format!("{name:038x}"), 10);
            write_object(&git_dir, "ff", &format!("{name:038x}"), 10);
        }
        write_object(&git_dir, "pack", "pack-1.pack", 1000);
        std::fs::write(git_dir.join("index"), [0u8; 100]).unwrap();
        assert_eq!(measure_later(&git_dir), (1500, 42));
        assert_eq!(measure_later(&git_dir), (1500, 2));

        std::thread::sleep(Duration::from_millis(50));
        write_object(&git_dir, "0a", "from-another-process", 7);
        write_object(&git_dir, "pack", "pack-1.pack", 3000);
        assert_eq!(measure_later(&git_dir), (3507, 23));

        std::fs::remove_dir_all(git_dir.join("objects/ff")).unwrap();
        assert_eq!(measure_later(&git_dir), (3307, 2));

        forget_store_size(&git_dir);
        assert_eq!(measure_later(&git_dir), (3307, 23));
    }

    #[test]
    fn unchanged_directory_timestamps_cannot_hide_growth_indefinitely() {
        let tmp = tempdir().unwrap();
        write_object(tmp.path(), "0a", "object", 10);
        assert_eq!(measure_later(tmp.path()), (10, 1));
        write_object(tmp.path(), "0a", "object", 20);
        for _ in 1..FULL_SCAN_INTERVAL {
            assert_eq!(measure_later(tmp.path()), (10, 0));
        }
        assert_eq!(measure_later(tmp.path()), (20, 1));
    }

    #[test]
    fn a_directory_that_just_changed_is_measured_again() {
        let tmp = tempdir().unwrap();
        let git_dir = tmp.path().join(".git");
        write_object(&git_dir, "0a", "first", 10);
        assert_eq!(store_size_bytes(&git_dir).unwrap(), 10);
        write_object(&git_dir, "0a", "second", 10);
        assert_eq!(store_size_bytes(&git_dir).unwrap(), 20);
    }
}
