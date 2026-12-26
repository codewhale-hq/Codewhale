use std::path::Path;

#[cfg(unix)]
fn entry_is_replaceable_with(
    file: &Path,
    euid: u32,
    writable: &dyn Fn(&Path) -> bool,
    entry_uid: &dyn Fn(&Path) -> Option<u32>,
    sticky: &dyn Fn(&Path) -> bool,
    read_only: &dyn Fn(&Path) -> bool,
) -> bool {
    let owned = |entry: &Path| {
        euid != 0 && entry != Path::new("/") && entry_uid(entry) == Some(euid) && !read_only(entry)
    };
    if writable(file) || owned(file) {
        return true;
    }
    let mut child = file;
    while let Some(dir) = child.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        if owned(dir) {
            return true;
        }
        if writable(dir) && (!sticky(dir) || entry_uid(child).is_none_or(|uid| uid == euid)) {
            return true;
        }
        child = dir;
    }
    false
}

#[cfg(unix)]
pub(super) fn engine_can_replace(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt as _;
    use std::os::unix::fs::MetadataExt as _;
    fn spelled(path: &Path) -> Option<std::ffi::CString> {
        std::ffi::CString::new(path.as_os_str().as_bytes()).ok()
    }
    let writable = |path: &Path| {
        // SAFETY: the pointer is a valid NUL-terminated path for the call's duration.
        spelled(path).is_none_or(|path| unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 })
    };
    let read_only = |path: &Path| {
        spelled(path).is_some_and(|path| {
            let mut found = std::mem::MaybeUninit::<libc::statvfs>::uninit();
            // SAFETY: both pointers are valid for the call, and `found` is read only on success.
            unsafe {
                libc::statvfs(path.as_ptr(), found.as_mut_ptr()) == 0
                    && found.assume_init().f_flag & libc::ST_RDONLY != 0
            }
        })
    };
    // SAFETY: geteuid has no preconditions.
    let euid = unsafe { libc::geteuid() };
    let entry_uid = |entry: &Path| std::fs::symlink_metadata(entry).ok().map(|meta| meta.uid());
    let sticky = |dir: &Path| std::fs::metadata(dir).is_ok_and(|meta| meta.mode() & 0o1000 != 0);
    let replaceable = |file: &Path| {
        entry_is_replaceable_with(file, euid, &writable, &entry_uid, &sticky, &read_only)
    };
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let canonical = path.canonicalize().unwrap_or_else(|_| absolute.clone());
    replaceable(&absolute) || replaceable(&canonical)
}

#[cfg(not(unix))]
pub(super) fn engine_can_replace(_path: &Path) -> bool {
    true
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_managed_file_is_replaceable_through_any_writable_ancestor() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let sealed_dir = root.path().join("etc");
        std::fs::create_dir(&sealed_dir)?;
        let file = sealed_dir.join("managed.toml");
        std::fs::write(&file, "")?;
        assert!(engine_can_replace(&file));
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o444))?;
        std::fs::set_permissions(&sealed_dir, std::fs::Permissions::from_mode(0o555))?;
        let through_grandparent = engine_can_replace(&file);
        std::fs::set_permissions(&sealed_dir, std::fs::Permissions::from_mode(0o755))?;
        assert!(through_grandparent);
        if !engine_can_replace(Path::new("/")) {
            assert!(!engine_can_replace(Path::new("/etc/passwd")));
        }
        Ok(())
    }

    #[test]
    fn owning_a_managed_file_or_its_directory_makes_it_replaceable() {
        let managed = Path::new("/etc/codewhale/managed.toml");
        let check = |owned: Option<&str>, read_only: bool| {
            entry_is_replaceable_with(
                managed,
                1000,
                &|_| false,
                &|entry| {
                    Some(if owned.is_some_and(|owned| entry == Path::new(owned)) {
                        1000
                    } else {
                        0
                    })
                },
                &|_| false,
                &|_| read_only,
            )
        };
        assert!(check(Some("/etc/codewhale/managed.toml"), false));
        assert!(check(Some("/etc/codewhale"), false));
        assert!(!check(Some("/etc/codewhale/managed.toml"), true));
        assert!(!check(None, false));
    }
}
