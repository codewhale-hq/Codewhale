use super::{Path, PathBuf, fs, is_own, lock, says_gone};
use std::collections::BTreeMap;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::sync::Mutex;

const LOOK: u32 = 0o500;
const ALL: u32 = 0o700;

/// What a second look says about an entry that could not be looked up.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Sight {
    Gone,
    /// No command can change that it stays out of sight.
    OutOfReach,
    /// A command may be able to show or hide what is at this path.
    Hidden(PathBuf),
}

pub(super) fn second_look(path: &Path, is_writable: impl Fn(&Path) -> bool) -> Sight {
    let Some((_, end, _)) = super::resolve(path) else {
        return Sight::OutOfReach;
    };
    if !is_writable(&end) {
        return Sight::OutOfReach;
    }
    let Err(error) = fs::symlink_metadata(&end) else {
        return Sight::Hidden(end);
    };
    if says_gone(&error) {
        return Sight::Gone;
    }
    let stays_closed = || {
        end.parent().is_none_or(|folder| {
            !is_writable(folder) || fs::metadata(folder).is_ok_and(|metadata| !is_own(&metadata))
        })
    };
    match error.raw_os_error() {
        Some(libc::ELOOP | libc::ENAMETOOLONG) => Sight::OutOfReach,
        Some(libc::EACCES) if stays_closed() => Sight::OutOfReach,
        _ => Sight::Hidden(end),
    }
}

fn is_denied(error: std::io::Error) -> bool {
    error.raw_os_error() == Some(libc::EACCES)
}

pub(super) fn denies_search(folder: &Path) -> bool {
    fs::symlink_metadata(folder.join(".")).is_err_and(is_denied)
}

pub(super) fn is_shut(folder: &Path) -> bool {
    fs::symlink_metadata(folder).is_ok_and(|metadata| metadata.is_dir() && is_own(&metadata))
        && (fs::read_dir(folder).is_err_and(is_denied) || denies_search(folder))
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Folder {
    device: u64,
    inode: u64,
    owner: u32,
}

impl Folder {
    pub(super) fn of(path: &Path) -> Option<(Self, u32)> {
        let metadata = fs::symlink_metadata(path).ok()?;
        (metadata.is_dir() && is_own(&metadata)).then(|| {
            let mode = metadata.permissions().mode();
            let folder = Self {
                device: metadata.dev(),
                inode: metadata.ino(),
                owner: mode & ALL,
            };
            (folder, mode)
        })
    }
}

#[derive(Debug, Default)]
pub(super) struct Access {
    before: BTreeMap<PathBuf, Folder>,
    changed: Mutex<BTreeMap<PathBuf, bool>>,
}

impl Access {
    pub(super) fn of<'path>(folders: impl IntoIterator<Item = &'path Path>) -> Self {
        let before = folders
            .into_iter()
            .filter_map(|path| Some((path.to_path_buf(), Folder::of(path)?.0)))
            .collect();
        Self {
            before,
            changed: Mutex::default(),
        }
    }

    pub(super) fn look_again(&self) -> BTreeMap<PathBuf, bool> {
        for (path, before) in &self.before {
            self.give_back(path, before, LOOK);
        }
        std::mem::take(&mut lock(&self.changed))
    }

    pub(super) fn reopen(&self, path: &Path) {
        let mut folders: Vec<&Path> = path.ancestors().skip(1).collect();
        folders.reverse();
        for folder in folders {
            if let Some(before) = self.before.get(folder) {
                self.give_back(folder, before, ALL);
            }
        }
    }

    fn give_back(&self, path: &Path, before: &Folder, needed: u32) {
        let Some((now, _)) = Folder::of(path) else {
            return;
        };
        if before.owner & !now.owner & needed == 0 || !before.is_same(&now) {
            return;
        }
        let is_open = before.restore(path);
        lock(&self.changed).insert(path.to_path_buf(), is_open.is_ok());
    }
}

impl Folder {
    fn is_same(&self, other: &Self) -> bool {
        (self.device, self.inode) == (other.device, other.inode)
    }

    fn mode_after(&self, metadata: &fs::Metadata) -> std::io::Result<u32> {
        if (metadata.dev(), metadata.ino()) != (self.device, self.inode) {
            return Err(std::io::Error::other("another folder is there now"));
        }
        Ok((metadata.permissions().mode() & 0o7777) | self.owner)
    }

    #[cfg(target_os = "linux")]
    pub(super) fn restore(&self, path: &Path) -> std::io::Result<()> {
        use std::os::fd::{AsRawFd, FromRawFd};
        let name = c_path(path)?;
        let flags = libc::O_PATH | libc::O_NOFOLLOW | libc::O_DIRECTORY | libc::O_CLOEXEC;
        // SAFETY: `name` is a NUL-terminated string that outlives the call.
        let descriptor = unsafe { libc::open(name.as_ptr(), flags) };
        if descriptor < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: the descriptor was just opened and nothing else owns it.
        let folder = unsafe { fs::File::from_raw_fd(descriptor) };
        let mode = self.mode_after(&folder.metadata()?)?;
        fs::set_permissions(
            format!("/proc/self/fd/{}", folder.as_raw_fd()),
            fs::Permissions::from_mode(mode),
        )
    }

    #[cfg(not(target_os = "linux"))]
    pub(super) fn restore(&self, path: &Path) -> std::io::Result<()> {
        let mode = self.mode_after(&fs::symlink_metadata(path)?)?;
        set_mode_without_following(path, mode)
    }
}

fn c_path(path: &Path) -> std::io::Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;
    Ok(std::ffi::CString::new(path.as_os_str().as_bytes())?)
}

#[cfg(not(target_os = "linux"))]
pub(super) fn set_mode_without_following(path: &Path, mode: u32) -> std::io::Result<()> {
    let path = c_path(path)?;
    let mode = libc::mode_t::try_from(mode).map_err(std::io::Error::other)?;
    // SAFETY: `path` is a NUL-terminated string that outlives the call.
    let result = unsafe {
        libc::fchmodat(
            libc::AT_FDCWD,
            path.as_ptr(),
            mode,
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}
