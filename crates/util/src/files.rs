//! Workspace-confined file operations shared by Fleet artifacts and its ledger.

use std::fs::File;
use std::io;
use std::path::{Component, Path};

#[cfg(all(unix, feature = "test-support"))]
thread_local! {
    pub static TEST_SYNC_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub struct ConfinedDirEntry {
    pub name: String,
    pub undecodable_name: Option<Vec<u8>>,
    pub is_dir: bool,
}

impl ConfinedDirEntry {
    pub fn new(name: &std::ffi::OsStr, is_dir: bool) -> Self {
        Self {
            name: name.to_string_lossy().into_owned(),
            undecodable_name: name
                .to_str()
                .is_none()
                .then(|| name.as_encoded_bytes().to_vec()),
            is_dir,
        }
    }
}

pub struct ConfinedDirListing {
    pub entries: Vec<ConfinedDirEntry>,
    pub total_entries: usize,
}

pub fn path_is_confined(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path.components().all(|component| match component {
            Component::Normal(name) => !cfg!(windows) || !name.as_encoded_bytes().contains(&b':'),
            _ => false,
        })
}

/// Whether `workspace` is the user's own home directory.
///
/// A session rooted at home is not a repository: everything below it is the
/// user's own global content, which the user may keep behind a link (for
/// example a junction onto another volume). Workspace confinement exists to
/// keep repository content from reaching outside itself, so a home workspace is
/// exempt from it.
pub fn workspace_is_user_home(workspace: &Path) -> bool {
    codewhale_paths::user_home().is_some_and(|home| same_directory(&home, workspace))
}

pub fn same_directory(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    match (left.canonicalize(), right.canonicalize()) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

/// The `.codewhale` state directory that owns `workspace`'s application state.
///
/// A home workspace is resolved: `~/.codewhale` may be a junction the user made
/// to keep state on another volume. Any other workspace returns its literal
/// `.codewhale`, which is still repository content. When a home state directory
/// exists but cannot be resolved, the literal path comes back and the caller
/// treats it as workspace content again — that fails closed instead of creating
/// a second state tree beside the one that cannot be reached.
#[must_use]
pub fn workspace_state_dir(workspace: &Path) -> std::path::PathBuf {
    let state = workspace.join(codewhale_paths::CODEWHALE_APP_DIR);
    resolved_home_state(workspace).unwrap_or(state)
}

/// `workspace`'s state directory as its real path, for a home workspace whose
/// `~/.codewhale` resolves. `None` is every other case: another workspace, a
/// missing directory (first run), or a link that cannot be reached right now.
fn resolved_home_state(workspace: &Path) -> Option<std::path::PathBuf> {
    if !workspace_is_user_home(workspace) {
        return None;
    }
    workspace
        .join(codewhale_paths::CODEWHALE_APP_DIR)
        .canonicalize()
        .ok()
}

/// Confinement root and state path for `relative` beneath the workspace's
/// Codewhale state directory. The tuple is `(root, path)`.
///
/// The root is the boundary a link walk starts from, and
/// [`reject_linked_path`] never examines the root itself — only what is below
/// it. So the root decides whether `.codewhale` is inspected:
///
/// - A home workspace resolves `~/.codewhale` once and uses its target as the
///   root: the user's own junction is the place they chose for state, and a
///   path below it is still walked.
/// - Every other workspace keeps itself as the root with `.codewhale` still
///   inside the path, so a repository-supplied link is refused exactly as it
///   was before this helper existed.
///
/// `relative` is joined as given and must be a relative path of literal
/// components. Every caller passes components it wrote itself; anything else
/// could step outside the state directory this root exists to bound, so the
/// contract is enforced in release builds too rather than only in debug ones.
#[must_use]
pub fn workspace_state_path(
    workspace: &Path,
    relative: &Path,
) -> (std::path::PathBuf, std::path::PathBuf) {
    assert!(
        path_is_confined(relative),
        "workspace state path must be a relative path of literal components: {}",
        relative.display()
    );
    match resolved_home_state(workspace) {
        Some(resolved) => {
            let path = resolved.join(relative);
            (resolved, path)
        }
        // A missing directory is the first run, created inside the home
        // workspace itself. A directory that exists but cannot be resolved fails
        // closed against the strict root rather than writing a second state
        // tree beside the one that cannot be reached.
        None => (
            workspace.to_path_buf(),
            workspace
                .join(codewhale_paths::CODEWHALE_APP_DIR)
                .join(relative),
        ),
    }
}

/// Refuse `path` when any existing component below `root` is a link. The
/// walk stops at the first component that does not exist yet, so a path that
/// is about to be created through a real directory chain passes. This is a
/// lexical check made before the use; prefer [`WorkspaceFile`] where the
/// caller can open through it, and use this for paths a library call (a
/// directory listing, a removal) takes by name.
pub fn reject_linked_path(root: &Path, path: &Path) -> io::Result<()> {
    let relative = path.strip_prefix(root).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} must stay within {}", path.display(), root.display()),
        )
    })?;
    let mut current = root.to_path_buf();
    for component in relative.components() {
        current.push(component);
        match std::fs::symlink_metadata(&current) {
            Ok(metadata) if crate::path_identity::metadata_is_link_or_reparse(&metadata) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("Refusing symlinked path {}", current.display()),
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn invalid_path() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "Fleet artifact path must stay within the workspace",
    )
}

#[cfg(unix)]
fn open_confined_dir_fd(
    workspace: &Path,
    relative: Option<&Path>,
    create: bool,
    shared: bool,
    resolve_root: bool,
    expected_root: Option<&File>,
) -> io::Result<File> {
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    if let Some(rel) = relative
        && !path_is_confined(rel)
    {
        return Err(invalid_path());
    }
    let workspace = if resolve_root {
        workspace.canonicalize()?
    } else {
        if !workspace.is_absolute() {
            return Err(invalid_path());
        }
        workspace.to_path_buf()
    };
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let fd = unsafe {
        libc::open(
            c"/".as_ptr(),
            libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let fd = unsafe {
        libc::open(
            c"/".as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let mut directory = unsafe { File::from_raw_fd(fd) };
    let empty = Path::new("");
    for (path, may_create, check_root) in [
        (workspace.as_path(), false, expected_root),
        (relative.unwrap_or(empty), create, None),
    ] {
        for component in path.components() {
            let Component::Normal(name) = component else {
                if component == Component::RootDir {
                    continue;
                }
                return Err(invalid_path());
            };
            let name = std::ffi::CString::new(name.as_bytes())?;
            #[cfg(any(target_os = "linux", target_os = "android"))]
            let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
            #[cfg(not(any(target_os = "linux", target_os = "android")))]
            let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
            let mut fd = unsafe { libc::openat(directory.as_raw_fd(), name.as_ptr(), flags) };
            if fd < 0 && may_create && io::Error::last_os_error().kind() == io::ErrorKind::NotFound
            {
                let mode = if shared { 0o777 } else { 0o700 };
                if unsafe { libc::mkdirat(directory.as_raw_fd(), name.as_ptr(), mode) } != 0
                    && io::Error::last_os_error().kind() != io::ErrorKind::AlreadyExists
                {
                    return Err(io::Error::last_os_error());
                }
                fd = unsafe { libc::openat(directory.as_raw_fd(), name.as_ptr(), flags) };
            }
            if fd < 0 {
                let err = io::Error::last_os_error();
                if matches!(err.raw_os_error(), Some(libc::ENOTDIR) | Some(libc::ELOOP)) {
                    let mut st: libc::stat = unsafe { std::mem::zeroed() };
                    if unsafe {
                        libc::fstatat(
                            directory.as_raw_fd(),
                            name.as_ptr(),
                            &mut st,
                            libc::AT_SYMLINK_NOFOLLOW,
                        )
                    } == 0
                        && (st.st_mode & libc::S_IFMT) == libc::S_IFLNK
                    {
                        return Err(io::Error::from_raw_os_error(libc::ELOOP));
                    }
                }
                return Err(err);
            }
            directory = unsafe { File::from_raw_fd(fd) };
        }
        if let Some(expected) = check_root
            && !same_file(&directory, expected)?
        {
            return Err(invalid_path());
        }
    }
    let real_fd = unsafe {
        libc::openat(
            directory.as_raw_fd(),
            c".".as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if real_fd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(real_fd) })
}

#[cfg(unix)]
struct DirStream(*mut libc::DIR);

#[cfg(unix)]
impl Drop for DirStream {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                libc::closedir(self.0);
            }
        }
    }
}

fn collect_listing(
    max_entries: usize,
    walk: impl FnOnce(&mut dyn FnMut(ConfinedDirEntry) -> io::Result<()>) -> io::Result<()>,
) -> io::Result<ConfinedDirListing> {
    let mut entries = Vec::new();
    let mut total_entries = 0;
    walk(&mut |entry| {
        total_entries += 1;
        if entries.len() < max_entries {
            entries.push(entry);
        }
        Ok(())
    })?;
    Ok(ConfinedDirListing {
        entries,
        total_entries,
    })
}

pub fn ensure_private_subdirectory(workspace: &Path, relative: &Path) -> io::Result<()> {
    if !path_is_confined(relative) {
        return Err(invalid_path());
    }
    #[cfg(unix)]
    {
        open_confined_dir_fd(workspace, Some(relative), true, false, true, None).map(drop)
    }
    #[cfg(windows)]
    {
        WindowsDirectory::open_inner(&workspace.join(relative), true, false).map(drop)
    }
    #[cfg(not(any(unix, windows)))]
    {
        Err(io::ErrorKind::Unsupported.into())
    }
}

pub fn read_confined_dir(
    workspace: &Path,
    relative: Option<&Path>,
    max_entries: usize,
) -> io::Result<ConfinedDirListing> {
    collect_listing(max_entries, |visit| {
        visit_confined_dir(workspace, relative, visit)
    })
}

pub fn read_confined_dir_bounded(
    workspace: &Path,
    relative: Option<&Path>,
    max_entries: usize,
    mut cancelled: impl FnMut() -> bool,
) -> io::Result<(Vec<ConfinedDirEntry>, bool)> {
    if cancelled() {
        return Err(io::ErrorKind::Interrupted.into());
    }
    let mut entries = Vec::new();
    let mut truncated = false;
    let walked = walk_confined_dir(
        workspace,
        relative,
        |entry| {
            if entries.len() == max_entries {
                truncated = true;
                return Err(io::ErrorKind::Interrupted.into());
            }
            entries.push(entry);
            Ok(())
        },
        cancelled,
    );
    if !truncated {
        walked?;
    }
    Ok((entries, truncated))
}

pub fn visit_confined_dir(
    workspace: &Path,
    relative: Option<&Path>,
    visit: impl FnMut(ConfinedDirEntry) -> io::Result<()>,
) -> io::Result<()> {
    walk_confined_dir(workspace, relative, visit, || false)
}

#[cfg(unix)]
pub fn read_dir_from_fd(
    dir_file: &File,
    max_entries: usize,
    cancelled: impl FnMut() -> bool,
) -> io::Result<ConfinedDirListing> {
    collect_listing(max_entries, |visit| {
        visit_dir_from_fd(dir_file, visit, cancelled)
    })
}

#[cfg(unix)]
pub fn visit_dir_from_fd(
    dir_file: &File,
    mut visit: impl FnMut(ConfinedDirEntry) -> io::Result<()>,
    mut cancelled: impl FnMut() -> bool,
) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let iter_fd = unsafe { libc::dup(dir_file.as_raw_fd()) };
    if iter_fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let raw_dir = unsafe { libc::fdopendir(iter_fd) };
    if raw_dir.is_null() {
        let error = io::Error::last_os_error();
        unsafe { libc::close(iter_fd) };
        return Err(error);
    }
    let stream = DirStream(raw_dir);

    loop {
        if cancelled() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "directory listing cancelled",
            ));
        }
        let entry = unsafe { libc::readdir(stream.0) };
        if entry.is_null() {
            break;
        }
        let name_cstr = unsafe { std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()) };
        let name_bytes = name_cstr.to_bytes();
        if name_bytes == b"." || name_bytes == b".." {
            continue;
        }
        let mut stat = std::mem::MaybeUninit::<libc::stat>::zeroed();
        let st_ok = unsafe {
            libc::fstatat(
                dir_file.as_raw_fd(),
                name_cstr.as_ptr(),
                stat.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        } == 0;
        let is_dir = if st_ok {
            let stat = unsafe { stat.assume_init() };
            (stat.st_mode & libc::S_IFMT) == libc::S_IFDIR
        } else {
            false
        };
        visit(ConfinedDirEntry::new(
            std::os::unix::ffi::OsStrExt::from_bytes(name_bytes),
            is_dir,
        ))?;
    }
    Ok(())
}

#[cfg(unix)]
fn walk_confined_dir(
    workspace: &Path,
    relative: Option<&Path>,
    visit: impl FnMut(ConfinedDirEntry) -> io::Result<()>,
    cancelled: impl FnMut() -> bool,
) -> io::Result<()> {
    let normalized = relative.filter(|p| !p.as_os_str().is_empty() && *p != Path::new("."));
    let dir_file = open_confined_dir_fd(workspace, normalized, false, true, true, None)?;
    visit_dir_from_fd(&dir_file, visit, cancelled)
}

#[cfg(unix)]
#[derive(Debug)]
pub struct WorkspaceFile {
    directory: File,
    filename: std::ffi::CString,
    /// A user's own workspace file rather than a private store entry: new
    /// entries take the process umask and replacement keeps the existing
    /// permission bits instead of narrowing them to owner-only.
    shared: bool,
}

#[cfg(unix)]
impl WorkspaceFile {
    /// Private store entry: created files are 0600, created parents 0700, and
    /// every replacement is owner-only again.
    pub fn open(workspace: &Path, relative: &Path, create: bool) -> io::Result<Self> {
        Self::open_confined(workspace, relative, create, false, true, None)
    }

    /// A user's workspace file, edited in place: created entries follow the
    /// umask and replacement preserves the file's permission bits (an
    /// executable script stays executable). Confinement is unchanged.
    pub fn open_shared(workspace: &Path, relative: &Path, create: bool) -> io::Result<Self> {
        Self::open_confined(workspace, relative, create, true, true, None)
    }

    pub fn open_shared_in(
        workspace: &Path,
        expected_root: &File,
        relative: &Path,
        create: bool,
    ) -> io::Result<Self> {
        Self::open_confined(
            workspace,
            relative,
            create,
            true,
            false,
            Some(expected_root),
        )
    }

    /// An already captured absolute root: reject later root/ancestor links.
    pub fn open_delivery(workspace: &Path, relative: &Path) -> io::Result<Self> {
        Self::open_confined(workspace, relative, false, false, false, None)
    }

    /// Open under a root that may itself be reached through user-owned links:
    /// the application's own state directory, which a user may have relocated
    /// behind a symlink. The Unix opener already resolves the root and still
    /// refuses every link below it, so this is the same call under a name that
    /// says why a caller wants it. Not for a caller-supplied workspace root.
    pub fn open_resolved_root(workspace: &Path, relative: &Path, create: bool) -> io::Result<Self> {
        Self::open(workspace, relative, create)
    }

    fn open_confined(
        workspace: &Path,
        relative: &Path,
        create: bool,
        shared: bool,
        resolve_root: bool,
        expected_root: Option<&File>,
    ) -> io::Result<Self> {
        use std::os::unix::ffi::OsStrExt;
        if !path_is_confined(relative) {
            return Err(invalid_path());
        }
        let parents = relative.parent().ok_or_else(invalid_path)?;
        let directory = open_confined_dir_fd(
            workspace,
            (!parents.as_os_str().is_empty()).then_some(parents),
            create,
            shared,
            resolve_root,
            expected_root,
        )?;
        Ok(Self {
            directory,
            filename: std::ffi::CString::new(
                relative.file_name().ok_or_else(invalid_path)?.as_bytes(),
            )?,
            shared,
        })
    }

    fn create_mode(&self) -> libc::c_uint {
        if self.shared { 0o666 } else { 0o600 }
    }

    pub fn sibling(&self, name: &str) -> io::Result<Self> {
        if !path_is_confined(Path::new(name)) || Path::new(name).components().count() != 1 {
            return Err(invalid_path());
        }
        Ok(Self {
            directory: self.directory.try_clone()?,
            filename: std::ffi::CString::new(name)?,
            shared: self.shared,
        })
    }

    pub fn open_update(&self, create: bool, append: bool) -> io::Result<File> {
        self.open_with_flags(
            libc::O_RDWR
                | if create { libc::O_CREAT } else { 0 }
                | if append { libc::O_APPEND } else { 0 },
        )
    }

    pub fn open_file(&self) -> io::Result<File> {
        self.open_with_flags(libc::O_RDONLY)
    }

    /// Reads a file another process may hold open for writing. Unix opens do
    /// not exclude writers, so this is [`Self::open_file`].
    pub fn open_file_shared(&self) -> io::Result<File> {
        self.open_file()
    }

    pub fn open_write(&self, append: bool) -> io::Result<File> {
        self.open_with_flags(
            libc::O_WRONLY | libc::O_CREAT | if append { libc::O_APPEND } else { 0 },
        )
    }

    fn open_with_flags(&self, flags: libc::c_int) -> io::Result<File> {
        self.open_with_flags_and_max_links(flags, 1)
    }

    fn open_with_flags_and_max_links(
        &self,
        flags: libc::c_int,
        max_links: u64,
    ) -> io::Result<File> {
        use std::os::fd::{AsRawFd, FromRawFd};
        use std::os::unix::fs::MetadataExt;
        // macOS can fail an `openat(O_CREAT)` with ENOENT while another thread
        // is creating the same name through the same pinned directory, even
        // though the parent exists. The loser of that race only has to ask
        // again: the file is there by then. The retry is bounded and applies
        // only when creating, so a vanished parent still fails.
        let mut attempts = 0;
        let fd = loop {
            // SAFETY: a pinned parent and validated basename; never follows links.
            let fd = unsafe {
                libc::openat(
                    self.directory.as_raw_fd(),
                    self.filename.as_ptr(),
                    flags | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
                    self.create_mode(),
                )
            };
            if fd >= 0 {
                break fd;
            }
            let error = io::Error::last_os_error();
            attempts += 1;
            if flags & libc::O_CREAT != 0 && error.kind() == io::ErrorKind::NotFound && attempts < 4
            {
                std::thread::yield_now();
                continue;
            }
            return Err(error);
        };
        // SAFETY: fd is freshly owned.
        let file = unsafe { File::from_raw_fd(fd) };
        let metadata = file.metadata()?;
        if !metadata.is_file() || !(1..=max_links).contains(&metadata.nlink()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Fleet file must be a regular, non-hard-linked file",
            ));
        }
        Ok(file)
    }

    pub fn publish(&self, bytes: &[u8]) -> io::Result<()> {
        self.atomic_write(bytes, false)
    }

    pub fn publish_from_reader(&self, reader: &mut impl io::Read) -> io::Result<()> {
        self.atomic_write_retained(reader, false, None, true)
            .map(drop)
    }

    pub fn replace(&self, bytes: &[u8]) -> io::Result<()> {
        self.atomic_write(bytes, true)
    }

    pub fn replace_siblings(&self, files: &[(String, Vec<u8>)]) -> io::Result<()> {
        for group in files.chunks(crate::utils::ATOMIC_BATCH_GROUP) {
            self.replace_sibling_group(group)?;
        }
        self.sync_parent()
    }

    fn replace_sibling_group(&self, files: &[(String, Vec<u8>)]) -> io::Result<()> {
        let mut staged = Vec::with_capacity(files.len());
        let mut published = 0;
        let mut result = (|| {
            for (name, bytes) in files {
                let target = self.sibling(name)?;
                let (temporary, file) = target.create_temporary()?;
                staged.push((target, temporary, file));
                let (target, _, file) = staged.last_mut().expect("entry was just staged");
                if target.shared {
                    target.copy_permissions_to(file)?;
                }
                io::Write::write_all(file, bytes)?;
            }
            for (index, (_, _, file)) in staged.iter().enumerate() {
                #[cfg(all(unix, feature = "test-support"))]
                TEST_SYNC_COUNT.set(TEST_SYNC_COUNT.get() + 1);
                crate::utils::sync_staged_file(file, index + 1 == staged.len())?;
            }
            for (target, temporary, _) in &staged {
                target.rename_temporary(temporary)?;
                published += 1;
            }
            Ok(())
        })();
        for (target, temporary, _) in &staged[published..] {
            result = result.and(target.remove_temporary(temporary));
        }
        result
    }

    fn create_temporary(&self) -> io::Result<(std::ffi::CString, File)> {
        use std::os::fd::{AsRawFd, FromRawFd};
        let temporary =
            std::ffi::CString::new(format!(".fleet-write-{}.tmp", uuid::Uuid::new_v4()))
                .expect("generated basename");
        // SAFETY: parent is pinned; exclusive creation cannot follow a link.
        let fd = unsafe {
            libc::openat(
                self.directory.as_raw_fd(),
                temporary.as_ptr(),
                libc::O_RDWR | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                self.create_mode(),
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: fd is freshly owned.
        Ok((temporary, unsafe { File::from_raw_fd(fd) }))
    }

    fn rename_temporary(&self, temporary: &std::ffi::CStr) -> io::Result<()> {
        use std::os::fd::AsRawFd;
        // SAFETY: both basenames are anchored to the same open parent.
        // Replacement changes the directory entry, never a symlink target.
        if unsafe {
            libc::renameat(
                self.directory.as_raw_fd(),
                temporary.as_ptr(),
                self.directory.as_raw_fd(),
                self.filename.as_ptr(),
            )
        } != 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn remove_temporary(&self, temporary: &std::ffi::CStr) -> io::Result<()> {
        use std::os::fd::AsRawFd;
        // SAFETY: unlink this call's exclusive temporary basename.
        if unsafe { libc::unlinkat(self.directory.as_raw_fd(), temporary.as_ptr(), 0) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn atomic_write(&self, bytes: &[u8], replace: bool) -> io::Result<()> {
        self.atomic_write_retained(&mut io::Cursor::new(bytes), replace, None, true)
            .map(drop)
    }

    pub fn publish_retained(&self, bytes: &[u8], executable: bool) -> io::Result<File> {
        self.atomic_write_retained(
            &mut io::Cursor::new(bytes),
            false,
            Some(if executable { 0o755 } else { 0o644 }),
            true,
        )
    }

    pub fn publish_private_retained(&self, bytes: &[u8]) -> io::Result<File> {
        self.atomic_write_retained(&mut io::Cursor::new(bytes), false, Some(0o600), true)
    }

    fn atomic_write_retained(
        &self,
        reader: &mut impl io::Read,
        replace: bool,
        mode: Option<u32>,
        sync_parent: bool,
    ) -> io::Result<File> {
        use std::os::fd::AsRawFd;
        let (temporary, mut file) = self.create_temporary()?;
        let result = (|| {
            if self.shared && replace {
                self.copy_permissions_to(&file)?;
            }
            if let Some(mode) = mode {
                use std::os::unix::fs::PermissionsExt;
                // The file was just created with the caller's access bits, so
                // this only matters on a mount that applied its own. There it
                // answers EPERM for every `chmod`, and the delivery still has
                // to land: the handle, the single link and the publication
                // below are what this writer guarantees.
                if let Err(error) = file.set_permissions(std::fs::Permissions::from_mode(mode))
                    && (mode == 0o600 || !mount_cannot_extend_guard(&self.directory))
                {
                    return Err(error);
                }
                if mode == 0o600 && file.metadata()?.permissions().mode() & 0o777 != mode {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "private publication requires mode 0600",
                    ));
                }
            }
            io::copy(reader, &mut file)?;
            #[cfg(all(unix, feature = "test-support"))]
            TEST_SYNC_COUNT.set(TEST_SYNC_COUNT.get() + 1);
            file.sync_all()?;
            if !replace
                && rename_exclusive(
                    self.directory.as_raw_fd(),
                    &temporary,
                    self.directory.as_raw_fd(),
                    &self.filename,
                )?
            {
                return Ok(true);
            }
            if replace {
                self.rename_temporary(&temporary)?;
                return Ok(true);
            }
            // SAFETY: both basenames are anchored to the same open parent.
            if unsafe {
                libc::linkat(
                    self.directory.as_raw_fd(),
                    temporary.as_ptr(),
                    self.directory.as_raw_fd(),
                    self.filename.as_ptr(),
                    0,
                )
            } != 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(false)
        })();
        // Successful rename already consumed this temporary entry. Never
        // unlink the vacant old name, which another writer could now reuse.
        if !matches!(result, Ok(true)) {
            self.remove_temporary(&temporary)?;
        }
        result?;
        if sync_parent {
            self.sync_parent()?;
        }
        Ok(file)
    }

    pub fn open_retained(&self) -> io::Result<File> {
        self.open_retained_with_max_links(1)
    }

    /// Open a delivery file while bounding its permitted Unix hard-link count.
    pub fn open_retained_with_max_links(&self, max_links: u64) -> io::Result<File> {
        self.open_with_flags_and_max_links(libc::O_RDONLY, max_links)
    }

    pub fn identity_probe(&self) -> io::Result<File> {
        self.identity_probe_with_max_links(1)
    }

    /// Probe a delivery path while bounding its permitted Unix hard-link count.
    pub fn identity_probe_with_max_links(&self, max_links: u64) -> io::Result<File> {
        self.open_with_flags_and_max_links(libc::O_RDONLY, max_links)
    }

    pub fn move_opened_to_sibling(&self, file: &File, destination: &Self) -> io::Result<()> {
        if !same_file(&self.directory, &destination.directory)? {
            return Err(invalid_path());
        }
        // Retirement must be one no-clobber rename. The link/unlink fallback
        // used by immutable publication is not a conditional move of an old entry.
        self.move_opened_to_directory(file, destination)
    }

    pub fn verify_delivery_owner(&self, file: &File) -> io::Result<()> {
        self.verify_delivery_owner_with_max_links(file, 1)
    }

    /// Verify parent and file ownership/permissions while bounding permitted links.
    pub fn verify_delivery_owner_with_max_links(
        &self,
        file: &File,
        max_links: u64,
    ) -> io::Result<()> {
        use std::os::unix::fs::MetadataExt;
        let owner = codewhale_config::private_directory::PrivateDirectory::current_user_id();
        let parent = self.directory.metadata()?;
        let entry = file.metadata()?;
        let public = parent.uid() != owner
            || parent.mode() & 0o022 != 0
            || entry.uid() != owner
            || entry.mode() & 0o022 != 0;
        // A mount that reports an owner and mode of its own (HarmonyOS hmdfs
        // reports the logged-in user's uid and a group-writable mode for every
        // object) cannot satisfy any of those fields. Only a disagreement asks
        // the mount, so a filesystem that stores them never pays for the probe
        // and a delivery that already looks private is never delayed.
        if public && !mount_cannot_extend_guard(&self.directory) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "delivery file and retained parent must be owned by the current user and not writable by group or others",
            ));
        }
        if !same_file(file, &self.identity_probe_with_max_links(max_links)?)? {
            return Err(invalid_path());
        }
        Ok(())
    }

    pub fn move_opened_to_directory(&self, file: &File, destination: &Self) -> io::Result<()> {
        self.move_opened_to_directory_with_max_links(file, destination, 1)
    }

    /// Move an opened delivery entry into a destination directory while bounding permitted links.
    pub fn move_opened_to_directory_with_max_links(
        &self,
        file: &File,
        destination: &Self,
        max_links: u64,
    ) -> io::Result<()> {
        use std::os::fd::AsRawFd;
        if !same_file(file, &self.identity_probe_with_max_links(max_links)?)? {
            return Err(invalid_path());
        }
        if !rename_exclusive(
            self.directory.as_raw_fd(),
            &self.filename,
            destination.directory.as_raw_fd(),
            &destination.filename,
        )? {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "exclusive retirement is unavailable",
            ));
        }
        Ok(())
    }

    pub fn unlink_opened(&self, file: &File) -> io::Result<()> {
        self.unlink_opened_with_max_links(file, 1)
    }

    /// Unlink an opened delivery entry after verifying its private parent and bounded links.
    pub fn unlink_opened_with_max_links(&self, file: &File, max_links: u64) -> io::Result<()> {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::MetadataExt;
        let parent = self.directory.metadata()?;
        let public = parent.mode() & 0o077 != 0 || parent.uid() != unsafe { libc::geteuid() };
        let unverified = public && !mount_cannot_extend_guard(&self.directory);
        if unverified || !same_file(file, &self.identity_probe_with_max_links(max_links)?)? {
            return Err(invalid_path());
        }
        if unsafe { libc::unlinkat(self.directory.as_raw_fd(), self.filename.as_ptr(), 0) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn sync_parent(&self) -> io::Result<()> {
        #[cfg(all(unix, feature = "test-support"))]
        TEST_SYNC_COUNT.set(TEST_SYNC_COUNT.get() + 1);
        self.directory.sync_all()
    }
}

#[cfg(unix)]
impl WorkspaceFile {
    /// Give the replacement the permission bits of the regular file it
    /// replaces. Set-id bits are never carried over; an absent target keeps
    /// the umask-derived creation mode.
    fn copy_permissions_to(&self, replacement: &File) -> io::Result<()> {
        use std::os::fd::AsRawFd;
        // SAFETY: zeroed plain-data struct, filled by fstatat on success.
        let mut stat: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: pinned parent, validated basename, and no link following.
        let found = unsafe {
            libc::fstatat(
                self.directory.as_raw_fd(),
                self.filename.as_ptr(),
                &mut stat,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if found != 0 {
            let error = io::Error::last_os_error();
            return if error.kind() == io::ErrorKind::NotFound {
                Ok(())
            } else {
                Err(error)
            };
        }
        if (stat.st_mode & libc::S_IFMT) != libc::S_IFREG {
            return Ok(());
        }
        // SAFETY: an owned, open descriptor; fchmod never follows a path.
        if unsafe { libc::fchmod(replacement.as_raw_fd(), stat.st_mode & 0o777) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

/// Publish `from` as `to` without replacing an existing entry, as the Windows
/// rename below does. `linkat` then `unlinkat` leaves the published file with
/// two links for a moment, and `open_with_flags` rejects a link count other
/// than 1, so a concurrent reader failed with InvalidData. `Ok(false)` sends
/// the caller back to `linkat`, which keeps that window: other Unixes, and any
/// kernel, filesystem or sandbox that refuses the exclusive rename.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn rename_exclusive(
    directory: libc::c_int,
    from: &std::ffi::CStr,
    destination: libc::c_int,
    to: &std::ffi::CStr,
) -> io::Result<bool> {
    // SAFETY: both basenames are anchored to their retained open parents.
    let renamed = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            directory,
            from.as_ptr(),
            destination,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    exclusive_rename_outcome(renamed == 0)
}

#[cfg(target_vendor = "apple")]
fn rename_exclusive(
    directory: libc::c_int,
    from: &std::ffi::CStr,
    destination: libc::c_int,
    to: &std::ffi::CStr,
) -> io::Result<bool> {
    // SAFETY: both basenames are anchored to their retained open parents.
    let renamed = unsafe {
        libc::renameatx_np(
            directory,
            from.as_ptr(),
            destination,
            to.as_ptr(),
            libc::RENAME_EXCL,
        )
    };
    exclusive_rename_outcome(renamed == 0)
}

#[cfg(all(
    unix,
    not(any(target_os = "linux", target_os = "android", target_vendor = "apple"))
))]
fn rename_exclusive(
    _: libc::c_int,
    _: &std::ffi::CStr,
    _: libc::c_int,
    _: &std::ffi::CStr,
) -> io::Result<bool> {
    Ok(false)
}

/// Only an existing target is final. Any other refusal falls back to `linkat`,
/// so publication is never worse off than before the exclusive rename.
#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
fn exclusive_rename_outcome(renamed: bool) -> io::Result<bool> {
    if renamed {
        return Ok(true);
    }
    let error = io::Error::last_os_error();
    if error.kind() == io::ErrorKind::AlreadyExists {
        return Err(error);
    }
    Ok(false)
}

#[cfg(windows)]
fn walk_confined_dir(
    workspace: &Path,
    relative: Option<&Path>,
    mut visit: impl FnMut(ConfinedDirEntry) -> io::Result<()>,
    mut cancelled: impl FnMut() -> bool,
) -> io::Result<()> {
    let normalized = relative.filter(|p| !p.as_os_str().is_empty() && *p != Path::new("."));
    if let Some(rel) = normalized
        && !path_is_confined(rel)
    {
        return Err(invalid_path());
    }
    let resolved = workspace.canonicalize()?;
    let root = WindowsDirectory::open(&resolved)?;
    let pinned = match normalized {
        Some(rel) => WindowsDirectory::open_inner(&resolved.join(rel), false, false)?,
        None => WindowsDirectory::open(&resolved)?,
    };

    for entry in std::fs::read_dir(&pinned.directory)? {
        if cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let entry = entry?;
        let file_type = entry.file_type()?;
        let is_reparse = file_type.is_symlink()
            || std::fs::symlink_metadata(entry.path())
                .ok()
                .is_some_and(|meta| crate::path_identity::metadata_is_link_or_reparse(&meta));
        visit(ConfinedDirEntry::new(
            &entry.file_name(),
            file_type.is_dir() && !is_reparse,
        ))?;
    }
    let _keep_root_pinned = root;
    Ok(())
}

/// Windows path fence shared by Fleet publication and Native sandbox ACL
/// admission. Every original absolute ancestor is opened without delete/write
/// sharing and without following reparse points before path-based calls.
#[cfg(windows)]
#[derive(Clone, Debug)]
pub struct WindowsDirectory {
    ancestors: Vec<std::sync::Arc<File>>,
    directory: std::path::PathBuf,
}

#[cfg(windows)]
impl WindowsDirectory {
    pub fn open(path: &Path) -> io::Result<Self> {
        Self::open_inner(path, false, false)
    }

    fn open_inner(path: &Path, create: bool, acl_target: bool) -> io::Result<Self> {
        if !path.is_absolute() {
            return Err(invalid_path());
        }
        let mut directory = std::path::PathBuf::new();
        let mut ancestors = Vec::new();
        let count = path.components().count();
        for (index, component) in path.components().enumerate() {
            if matches!(component, Component::ParentDir | Component::CurDir) {
                return Err(invalid_path());
            }
            directory.push(component.as_os_str());
            if matches!(component, Component::Prefix(_)) {
                continue;
            }
            let open = || Self::open_component(&directory, acl_target && index + 1 == count);
            let file = match open() {
                Err(error) if create && error.kind() == io::ErrorKind::NotFound => {
                    match std::fs::create_dir(&directory) {
                        Ok(()) => {}
                        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                        Err(error) => return Err(error),
                    }
                    open()?
                }
                result => result?,
            };
            ancestors.push(file);
        }
        Ok(Self {
            ancestors,
            directory,
        })
    }

    fn open_component(path: &Path, acl_target: bool) -> io::Result<std::sync::Arc<File>> {
        use std::os::windows::fs::OpenOptionsExt;
        let mut options = std::fs::OpenOptions::new();
        options.read(true).share_mode(1).custom_flags(0x0220_0000);
        if acl_target {
            // The Native ACL writer uses SetKernelObjectSecurity, which never
            // propagates to descendants; each child is fenced and granted
            // explicitly. So the target needs only READ_CONTROL|WRITE_DAC plus a
            // read right that records share access: read-only sharing still
            // blocks rename, delete and data writes while it is edited. Unlike
            // MAXIMUM_ALLOWED, which includes DELETE, it does not collide with a
            // live host whose current directory is this directory.
            use windows_sys::Win32::Storage::FileSystem::{
                FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, READ_CONTROL, WRITE_DAC,
            };
            options
                .access_mode(READ_CONTROL | WRITE_DAC | FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES);
        }
        let file = retry_windows_io(false, || options.open(path))?;
        let metadata = file.metadata()?;
        if crate::path_identity::metadata_is_link_or_reparse(&metadata) {
            return Err(invalid_path());
        }
        if !metadata.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                "target must be a directory",
            ));
        }
        Ok(std::sync::Arc::new(file))
    }

    pub fn child_path(&self, name: &std::ffi::OsStr) -> io::Result<std::path::PathBuf> {
        let name = Path::new(name);
        if !path_is_confined(name) || name.components().count() != 1 {
            return Err(invalid_path());
        }
        Ok(self.directory.join(name))
    }

    /// Extend the actual held direct-parent chain instead of reopening pinned
    /// ancestors by path.
    pub fn open_acl_child(&self, name: &std::ffi::OsStr) -> io::Result<Self> {
        let directory = self.child_path(name)?;
        let file = Self::open_component(&directory, true)?;
        let mut ancestors = self.ancestors.clone();
        ancestors.push(file);
        Ok(Self {
            ancestors,
            directory,
        })
    }

    pub fn open_acl(path: &Path) -> io::Result<Self> {
        Self::open_inner(path, false, true)
    }

    pub fn acl_handle(&self) -> io::Result<&File> {
        self.ancestors
            .last()
            .map(std::sync::Arc::as_ref)
            .ok_or_else(invalid_path)
    }
}

#[cfg(windows)]
#[derive(Debug)]
pub struct WorkspaceFile {
    // Retaining every ancestor without delete/write sharing prevents a path
    // swap or junction replacement while path-based Windows calls are running.
    _ancestors: Vec<std::sync::Arc<File>>,
    directory: std::path::PathBuf,
    filename: std::ffi::OsString,
}

#[cfg(windows)]
impl WorkspaceFile {
    pub fn open(workspace: &Path, relative: &Path, create: bool) -> io::Result<Self> {
        Self::open_confined(workspace, relative, create, None)
    }

    pub fn open_shared_in(
        workspace: &Path,
        expected_root: &File,
        relative: &Path,
        create: bool,
    ) -> io::Result<Self> {
        Self::open_confined(workspace, relative, create, Some(expected_root))
    }

    fn open_confined(
        workspace: &Path,
        relative: &Path,
        create: bool,
        expected_root: Option<&File>,
    ) -> io::Result<Self> {
        if !path_is_confined(relative) {
            return Err(invalid_path());
        }
        // Preserve the original spelling until links/reparse points have been
        // refused. Canonicalization must not turn a linked root into authority.
        let workspace = if workspace.is_absolute() {
            workspace.to_path_buf()
        } else {
            std::env::current_dir()?.join(workspace)
        };
        let root = WindowsDirectory::open(&workspace)?;
        if let Some(expected) = expected_root
            && !same_file(root.acl_handle()?, expected)?
        {
            return Err(invalid_path());
        }
        let target = workspace.join(relative.parent().ok_or_else(invalid_path)?);
        let pinned = WindowsDirectory::open_inner(&target, create, false)?;
        let mut ancestors = root.ancestors;
        ancestors.extend(pinned.ancestors);
        let directory = pinned.directory;
        Ok(Self {
            _ancestors: ancestors,
            directory,
            filename: relative.file_name().ok_or_else(invalid_path)?.to_owned(),
        })
    }

    /// Open under a root that may itself be reached through user-owned links:
    /// the application's own state directory, which a user may have relocated
    /// behind a junction. The root is resolved once to its real directory and
    /// the same link-refusing walk then runs, so links below the root are still
    /// refused. The caller must have created the root already. Not for a
    /// caller-supplied workspace root.
    pub fn open_resolved_root(workspace: &Path, relative: &Path, create: bool) -> io::Result<Self> {
        let resolved = workspace.canonicalize()?;
        Self::open(&resolved, relative, create)
    }

    pub fn open_delivery(workspace: &Path, relative: &Path) -> io::Result<Self> {
        Self::open(workspace, relative, false)
    }

    /// Windows has no Unix permission bits to preserve; see the Unix opener.
    pub fn open_shared(workspace: &Path, relative: &Path, create: bool) -> io::Result<Self> {
        Self::open(workspace, relative, create)
    }

    pub fn sibling(&self, name: &str) -> io::Result<Self> {
        if !path_is_confined(Path::new(name)) || Path::new(name).components().count() != 1 {
            return Err(invalid_path());
        }
        Ok(Self {
            _ancestors: self._ancestors.clone(),
            directory: self.directory.clone(),
            filename: name.into(),
        })
    }

    pub fn open_update(&self, create: bool, append: bool) -> io::Result<File> {
        self.open_with_access(create, append, true, true)
    }

    pub fn open_write(&self, append: bool) -> io::Result<File> {
        self.open_with_access(true, append, false, true)
    }

    /// Reads a file another process may hold open for writing (a running
    /// worker's log). [`Self::open_file`] denies concurrent writers, so it
    /// fails with a sharing violation while the writer is alive; this opens
    /// read-only with full sharing and applies the same regular, unlinked
    /// checks to the handle.
    pub fn open_file_shared(&self) -> io::Result<File> {
        self.open_with_access(false, false, true, false)
    }

    fn open_with_access(
        &self,
        create: bool,
        append: bool,
        read: bool,
        write: bool,
    ) -> io::Result<File> {
        use std::os::windows::fs::OpenOptionsExt;
        let file = std::fs::OpenOptions::new()
            .read(read)
            .write(write)
            .append(append)
            .create(create)
            .truncate(false)
            .share_mode(0x0000_0007)
            .custom_flags(0x0020_0000)
            .open(self.directory.join(&self.filename))?;
        let metadata = file.metadata()?;
        if !metadata.is_file()
            || crate::path_identity::metadata_is_link_or_reparse(&metadata)
            || crate::path_identity::windows_file_identity(&file)?.links != 1
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Fleet file must be regular and not linked",
            ));
        }
        Ok(file)
    }

    pub fn open_file(&self) -> io::Result<File> {
        // Existing protected reader rejects reparse points, hard links and
        // non-regular files, and denies concurrent writes/replacement.
        crate::bundle_file::open_bundle_file(&self.directory.join(&self.filename))
    }

    pub fn publish(&self, bytes: &[u8]) -> io::Result<()> {
        self.atomic_write(bytes, false)
    }

    pub fn publish_from_reader(&self, reader: &mut impl io::Read) -> io::Result<()> {
        self.atomic_write_retained(reader, false, false).map(drop)
    }

    pub fn replace(&self, bytes: &[u8]) -> io::Result<()> {
        self.atomic_write(bytes, true)
    }

    fn atomic_write(&self, bytes: &[u8], replace: bool) -> io::Result<()> {
        self.atomic_write_retained(&mut io::Cursor::new(bytes), replace, false)
            .map(drop)
    }

    pub fn replace_siblings(&self, files: &[(String, Vec<u8>)]) -> io::Result<()> {
        for (name, bytes) in files {
            self.sibling(name)?.replace(bytes)?;
        }
        Ok(())
    }

    pub fn publish_retained(&self, bytes: &[u8], _executable: bool) -> io::Result<File> {
        self.atomic_write_retained(&mut io::Cursor::new(bytes), false, false)
    }

    pub fn publish_private_retained(&self, bytes: &[u8]) -> io::Result<File> {
        self.atomic_write_retained(&mut io::Cursor::new(bytes), false, true)
    }

    pub fn open_retained(&self) -> io::Result<File> {
        crate::bundle_file::open_bundle_file_for_retirement(&self.directory.join(&self.filename))
    }

    /// Windows delivery files remain strictly single-link.
    pub fn open_retained_with_max_links(&self, _max_links: u64) -> io::Result<File> {
        self.open_retained()
    }

    pub fn identity_probe(&self) -> io::Result<File> {
        crate::bundle_file::open_bundle_identity_probe(&self.directory.join(&self.filename), false)
    }

    /// Windows delivery identity probes remain strictly single-link.
    pub fn identity_probe_with_max_links(&self, _max_links: u64) -> io::Result<File> {
        self.identity_probe()
    }

    pub fn move_opened_to_sibling(&self, file: &File, destination: &Self) -> io::Result<()> {
        if self.directory != destination.directory {
            return Err(invalid_path());
        }
        rename_windows_opened(file, &destination.filename, false)
    }

    pub fn sync_parent(&self) -> io::Result<()> {
        Ok(())
    }

    fn atomic_write_retained(
        &self,
        reader: &mut impl io::Read,
        replace: bool,
        private: bool,
    ) -> io::Result<File> {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            DELETE, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_READ,
        };

        let verbatim = private
            .then(|| windows_verbatim_path(self._ancestors.last().ok_or_else(invalid_path)?))
            .transpose()?;
        let directory = verbatim.as_deref().unwrap_or(&self.directory);
        let mut temporary = retry_windows_io(false, || {
            tempfile::Builder::new()
                .prefix(".fleet-write-")
                .make_in(directory, |path| {
                    if private {
                        return create_private_windows_publication(path);
                    }
                    std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .access_mode(FILE_GENERIC_READ | FILE_GENERIC_WRITE | DELETE)
                        .share_mode(FILE_SHARE_READ)
                        .open(path)
                })
        })?;
        let result = (|| {
            io::copy(reader, &mut temporary)?;
            temporary.as_file().sync_all()?;

            rename_windows_opened(temporary.as_file(), &self.filename, replace)
        })();
        match result {
            Ok(()) => {
                // The old name is vacant after the rename; do not unlink an
                // entry another process might create there afterwards.
                temporary.disable_cleanup(true);
                Ok(temporary.into_file())
            }
            Err(error) => {
                // Close the source's delete-denying handle before cleanup.
                temporary.into_temp_path().close()?;
                Err(error)
            }
        }
    }
}

#[cfg(windows)]
fn windows_verbatim_path(file: &File) -> io::Result<std::path::PathBuf> {
    use std::os::windows::{ffi::OsStringExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_NAME_NORMALIZED, GetFinalPathNameByHandleW, VOLUME_NAME_DOS,
    };

    let handle = file.as_raw_handle();
    let flags = FILE_NAME_NORMALIZED | VOLUME_NAME_DOS;
    let needed = unsafe { GetFinalPathNameByHandleW(handle, std::ptr::null_mut(), 0, flags) };
    if needed == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut buffer = vec![0; needed as usize];
    let written = unsafe { GetFinalPathNameByHandleW(handle, buffer.as_mut_ptr(), needed, flags) };
    if written == 0 {
        return Err(io::Error::last_os_error());
    }
    if written >= needed {
        return Err(invalid_path());
    }
    Ok(std::ffi::OsString::from_wide(&buffer[..written as usize]).into())
}

#[cfg(windows)]
fn create_private_windows_publication(path: &Path) -> io::Result<File> {
    use std::os::windows::{ffi::OsStrExt, io::FromRawHandle};
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{
        CREATE_NEW, CreateFileW, DELETE, FILE_ALL_ACCESS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_READ,
    };

    let acl = codewhale_config::windows_identity::OwnerOnlyAcl::new(FILE_ALL_ACCESS, false)
        .map_err(io::Error::other)?;
    let path = path
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect::<Vec<_>>();
    if path[..path.len() - 1].contains(&0) {
        return Err(invalid_path());
    }
    acl.with_security_attributes(|attributes| {
        let handle = unsafe {
            CreateFileW(
                path.as_ptr(),
                FILE_GENERIC_READ | FILE_GENERIC_WRITE | DELETE,
                FILE_SHARE_READ,
                attributes.cast(),
                CREATE_NEW,
                FILE_FLAG_OPEN_REPARSE_POINT,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Ok(Err(io::Error::last_os_error()));
        }
        Ok(Ok(unsafe { File::from_raw_handle(handle) }))
    })
    .map_err(io::Error::other)?
}

#[cfg(windows)]
fn retry_windows_io<T>(
    include_permission_denied: bool,
    mut op: impl FnMut() -> io::Result<T>,
) -> io::Result<T> {
    let mut attempt = 0;
    loop {
        match op() {
            Ok(value) => return Ok(value),
            Err(error)
                if matches!(error.raw_os_error(), Some(32 | 33))
                    || (include_permission_denied
                        && (error.kind() == io::ErrorKind::PermissionDenied
                            || error.raw_os_error() == Some(5))) =>
            {
                let Some(backoff) = crate::utils::windows_publish_retry_delay(&error, attempt)
                else {
                    return Err(error);
                };
                std::thread::sleep(backoff);
                attempt += 1;
            }
            Err(error) => return Err(error),
        }
    }
}

#[cfg(windows)]
pub fn rename_windows_opened(
    file: &File,
    filename: &std::ffi::OsStr,
    replace: bool,
) -> io::Result<()> {
    use std::mem::{offset_of, size_of};
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Wdk::Storage::FileSystem::{
        FILE_RENAME_INFORMATION, FileRenameInformation, NtSetInformationFile,
    };
    use windows_sys::Win32::Foundation::RtlNtStatusToDosError;
    use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;
    // MoveFileExW (including tempfile::persist) reopens the destination
    // directory with FILE_ADD_FILE, conflicting with our ancestor pins.
    // A native rename with no root handle and a single basename uses
    // the source file's existing parent instead. Keep all ancestor and
    // source handles pinned; never relax their write/delete guards.
    // https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntifs/ns-ntifs-_file_rename_information
    let name = filename.encode_wide().collect::<Vec<_>>();
    let name_bytes = name.len() * size_of::<u16>();
    let buffer_size = (offset_of!(FILE_RENAME_INFORMATION, FileName) + name_bytes)
        .max(size_of::<FILE_RENAME_INFORMATION>());
    let mut buffer = vec![0_usize; buffer_size.div_ceil(size_of::<usize>())];
    let rename = buffer.as_mut_ptr().cast::<FILE_RENAME_INFORMATION>();
    // SAFETY: the zeroed buffer is aligned and covers the struct plus
    // the complete UTF-16 basename; no root means the source's parent.
    unsafe {
        (*rename).Anonymous.ReplaceIfExists = u8::from(replace);
        (*rename).FileNameLength = name_bytes as u32;
        std::ptr::copy_nonoverlapping(name.as_ptr(), (*rename).FileName.as_mut_ptr(), name.len());
    }
    retry_windows_io(true, || {
        let mut status = IO_STATUS_BLOCK::default();
        // SAFETY: this synchronously opened file has DELETE access;
        // every handle and buffer remains live throughout the call.
        let result = unsafe {
            NtSetInformationFile(
                file.as_raw_handle(),
                &mut status,
                rename.cast(),
                buffer_size as u32,
                FileRenameInformation,
            )
        };
        if result >= 0 {
            Ok(())
        } else {
            // SAFETY: converts the returned NTSTATUS without dereferencing.
            Err(io::Error::from_raw_os_error(unsafe {
                RtlNtStatusToDosError(result) as i32
            }))
        }
    })
}

/// Whether `directory`'s filesystem reports an owner and mode of its own for
/// objects created in it, so neither can serve as evidence about this file.
///
/// The question is the one [`codewhale_config::private_directory::private_footing`]
/// answers, asked through the directory handle the caller already holds: no
/// path is involved, so nothing outside this directory can be reached, and the
/// answer is cached per directory so a write path pays for it at most once.
/// Only a directory this process cannot write to answers `false`, which keeps
/// the strict error above — that is a real problem, and not this one.
#[cfg(unix)]
fn mount_cannot_extend_guard(directory: &std::fs::File) -> bool {
    matches!(
        codewhale_config::private_directory::mount_footing_of(directory),
        codewhale_config::private_directory::PrivateFooting::Synthesised { .. }
    )
}

#[cfg(all(test, unix))]
mod unix_publication_tests {
    use super::*;
    use std::io::Read;

    /// Several threads creating one new name through their own pinned handles
    /// must all succeed. macOS can fail the losers of that race with ENOENT
    /// unless the open asks again.
    #[test]
    fn racing_creates_of_one_name_all_succeed() {
        let workspace = tempfile::tempdir().unwrap();
        for round in 0..40 {
            let relative = std::path::PathBuf::from(format!("locks-{round}/manager.lock"));
            std::thread::scope(|scope| {
                let workers: Vec<_> = (0..4)
                    .map(|_| {
                        scope.spawn(|| {
                            WorkspaceFile::open(workspace.path(), &relative, true)
                                .and_then(|file| file.open_update(true, false))
                        })
                    })
                    .collect();
                for worker in workers {
                    worker
                        .join()
                        .unwrap()
                        .expect("every racing create succeeds");
                }
            });
        }
    }

    #[test]
    fn a_racing_reader_never_sees_a_publication_half_done() {
        // Identical replays publish the same handle concurrently and the loser
        // reads the winner's file back. A reader that lands between linkat and
        // the temporary's unlink sees two links, which open_file rejects.
        let workspace = tempfile::tempdir().unwrap();
        for round in 0..50 {
            let relative = std::path::PathBuf::from(format!("receipt-{round}.json"));
            let writer = WorkspaceFile::open(workspace.path(), &relative, true).unwrap();
            let reader = WorkspaceFile::open(workspace.path(), &relative, false).unwrap();
            std::thread::scope(|scope| {
                let read = scope.spawn(|| {
                    loop {
                        match reader.open_file() {
                            Ok(mut file) => {
                                let mut bytes = Vec::new();
                                file.read_to_end(&mut bytes).unwrap();
                                break bytes;
                            }
                            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                                std::hint::spin_loop();
                            }
                            Err(error) => panic!("round {round}: {error}"),
                        }
                    }
                });
                writer.publish(b"receipt").unwrap();
                assert_eq!(read.join().unwrap(), b"receipt");
            });
        }
        assert_eq!(std::fs::read_dir(workspace.path()).unwrap().count(), 50);
    }

    #[test]
    fn sibling_batch_replaces_every_file_or_leaves_its_group_unchanged() {
        let workspace = tempfile::tempdir().unwrap();
        let anchor = WorkspaceFile::open(workspace.path(), Path::new("turn_0.json"), true).unwrap();
        let files: Vec<_> = (0..crate::utils::ATOMIC_BATCH_GROUP + 3)
            .map(|index| {
                (
                    format!("turn_{index}.json"),
                    format!("{index}").into_bytes(),
                )
            })
            .collect();
        anchor.replace_siblings(&files).unwrap();
        for (name, bytes) in &files {
            let path = workspace.path().join(name);
            assert_eq!(std::fs::read(&path).unwrap(), *bytes);
            assert_eq!(mode(&path), 0o600);
        }

        anchor
            .replace_siblings(&[
                ("turn_0.json".into(), b"changed".to_vec()),
                ("../escape.json".into(), b"changed".to_vec()),
            ])
            .unwrap_err();
        assert_eq!(
            std::fs::read(workspace.path().join("turn_0.json")).unwrap(),
            b"0"
        );
        assert_eq!(
            std::fs::read_dir(workspace.path()).unwrap().count(),
            files.len()
        );
    }

    fn mode(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::symlink_metadata(path)
            .unwrap()
            .permissions()
            .mode()
            & 0o7777
    }

    #[test]
    fn shared_replacement_keeps_the_existing_permission_bits() {
        use std::os::unix::fs::PermissionsExt;
        let workspace = tempfile::tempdir().unwrap();
        let script = workspace.path().join("deploy.sh");
        std::fs::write(&script, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        WorkspaceFile::open_shared(workspace.path(), Path::new("deploy.sh"), false)
            .unwrap()
            .replace(b"#!/bin/sh\necho edited\n")
            .unwrap();

        assert_eq!(std::fs::read(&script).unwrap(), b"#!/bin/sh\necho edited\n");
        assert_eq!(
            mode(&script),
            0o755,
            "an edit must not drop the executable bit"
        );
    }

    #[test]
    fn shared_replacement_drops_set_id_bits_and_keeps_owner_only_files_private() {
        use std::os::unix::fs::PermissionsExt;
        let workspace = tempfile::tempdir().unwrap();
        // Set-group-id on a file of one's own group is allowed unprivileged;
        // the sticky bit on a regular file is not (EFTYPE on macOS).
        for (name, before, after) in [("tool", 0o6750, 0o750), ("key.pem", 0o600, 0o600)] {
            let path = workspace.path().join(name);
            std::fs::write(&path, b"old").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(before)).unwrap();
            WorkspaceFile::open_shared(workspace.path(), Path::new(name), false)
                .unwrap()
                .replace(b"new")
                .unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), b"new");
            assert_eq!(mode(&path), after, "{name}");
        }
    }

    #[test]
    fn shared_creation_follows_the_umask_for_the_file_and_its_parents() {
        let workspace = tempfile::tempdir().unwrap();
        // std creates files as 0o666 and directories as 0o777 under the
        // process umask; read that back instead of changing the umask.
        let probe_file = workspace.path().join("probe-file");
        std::fs::write(&probe_file, b"").unwrap();
        let probe_dir = workspace.path().join("probe-dir");
        std::fs::create_dir(&probe_dir).unwrap();

        WorkspaceFile::open_shared(workspace.path(), Path::new("new/nested/notes.md"), true)
            .unwrap()
            .replace(b"notes")
            .unwrap();

        let created = workspace.path().join("new/nested/notes.md");
        assert_eq!(std::fs::read(&created).unwrap(), b"notes");
        assert_eq!(mode(&created), mode(&probe_file));
        assert_eq!(mode(&workspace.path().join("new")), mode(&probe_dir));
        assert_eq!(mode(&workspace.path().join("new/nested")), mode(&probe_dir));
    }

    #[test]
    fn private_replacement_and_creation_stay_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let workspace = tempfile::tempdir().unwrap();
        let ledger = workspace.path().join("fleet.jsonl");
        std::fs::write(&ledger, b"old").unwrap();
        std::fs::set_permissions(&ledger, std::fs::Permissions::from_mode(0o644)).unwrap();

        WorkspaceFile::open(workspace.path(), Path::new("fleet.jsonl"), false)
            .unwrap()
            .replace(b"compacted")
            .unwrap();
        assert_eq!(mode(&ledger), 0o600);

        WorkspaceFile::open(workspace.path(), Path::new("private/receipt.json"), true)
            .unwrap()
            .publish(b"receipt")
            .unwrap();
        assert_eq!(mode(&workspace.path().join("private")), 0o700);
        assert_eq!(mode(&workspace.path().join("private/receipt.json")), 0o600);
    }

    #[test]
    fn read_confined_dir_lists_entries_and_refuses_symlinks() {
        let workspace = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::create_dir(workspace.path().join("sub")).unwrap();
        std::fs::write(workspace.path().join("sub/file.txt"), "hi").unwrap();
        std::os::unix::fs::symlink(outside.path(), workspace.path().join("out")).unwrap();
        std::os::unix::fs::symlink(workspace.path().join("sub"), workspace.path().join("alias"))
            .unwrap();

        let root_listing = read_confined_dir(workspace.path(), None, 100).unwrap();
        assert_eq!(root_listing.total_entries, 3);
        let sub_entry = root_listing
            .entries
            .iter()
            .find(|e| e.name == "sub")
            .unwrap();
        assert!(sub_entry.is_dir);
        let link_entry = root_listing
            .entries
            .iter()
            .find(|e| e.name == "out")
            .unwrap();
        assert!(!link_entry.is_dir);

        let sub_listing = read_confined_dir(workspace.path(), Some(Path::new("sub")), 100).unwrap();
        assert_eq!(sub_listing.entries.len(), 1);
        assert_eq!(sub_listing.entries[0].name, "file.txt");

        assert!(read_confined_dir(workspace.path(), Some(Path::new("out")), 100).is_err());
        assert!(read_confined_dir(workspace.path(), Some(Path::new("alias")), 100).is_err());
        assert!(read_confined_dir(workspace.path(), Some(Path::new("../escape")), 100).is_err());
    }
}

#[cfg(all(test, windows))]
mod windows_publication_tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    #[test]
    fn publication_and_replacement_keep_ancestor_write_and_delete_guards() {
        let workspace = tempfile::tempdir().unwrap();
        let parent = workspace.path().join("private");
        let ledger =
            WorkspaceFile::open(workspace.path(), Path::new("private/fleet.jsonl"), true).unwrap();
        let forbidden = std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(0x0220_0000)
            .open(&parent)
            .unwrap_err();
        assert_eq!(forbidden.raw_os_error(), Some(32));
        assert!(std::fs::rename(&parent, workspace.path().join("swapped")).is_err());

        // Both fail with MoveFileExW while the destination parent is pinned.
        ledger.publish(b"first").unwrap();
        ledger.replace(b"compacted").unwrap();
        assert_eq!(
            std::fs::read(parent.join("fleet.jsonl")).unwrap(),
            b"compacted"
        );
        assert_eq!(std::fs::read_dir(&parent).unwrap().count(), 1);
    }

    #[test]
    fn replacement_survives_a_short_lived_reader_without_delete_sharing() {
        let workspace = tempfile::tempdir().unwrap();
        let relative = Path::new("fleet.jsonl");
        let ledger = WorkspaceFile::open(workspace.path(), relative, true).unwrap();
        ledger.publish(b"first").unwrap();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0x1 | 0x2)
            .open(workspace.path().join(relative))
            .unwrap();
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            drop(held);
        });
        ledger.replace(b"compacted").unwrap();
        release.join().unwrap();
        assert_eq!(
            std::fs::read(workspace.path().join(relative)).unwrap(),
            b"compacted"
        );
    }

    #[test]
    fn immutable_publication_preserves_existing_bytes_and_removes_its_temporary() {
        let workspace = tempfile::tempdir().unwrap();
        let artifact =
            WorkspaceFile::open(workspace.path(), Path::new("receipt.json"), true).unwrap();
        artifact.publish(b"receipt").unwrap();
        assert_eq!(
            artifact.publish(b"replacement").unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(
            std::fs::read(workspace.path().join("receipt.json")).unwrap(),
            b"receipt"
        );
        assert_eq!(std::fs::read_dir(workspace.path()).unwrap().count(), 1);
    }

    #[test]
    fn artifact_paths_cannot_name_windows_alternate_data_streams() {
        for path in ["receipt.json:private", "dir/receipt:private", ":stream"] {
            assert!(
                !path_is_confined(Path::new(path)),
                "accepted stream path {path}"
            );
        }
    }
}

#[cfg(all(test, windows))]
mod windows_root_link_tests {
    use super::*;

    #[test]
    fn private_publication_uses_a_verbatim_parent_beyond_max_path() {
        use std::io::{Read, Seek};

        let temp = tempfile::tempdir().unwrap();
        let component = "folder".repeat(10);
        let mut relative = std::path::PathBuf::new();
        for _ in 0..5 {
            relative.push(&component);
        }
        std::fs::create_dir_all(temp.path().join(&relative)).unwrap();
        relative.push("export.ndjson");
        let target = WorkspaceFile::open_delivery(temp.path(), &relative).unwrap();
        let mut retained = target.publish_private_retained(b"initial\n").unwrap();
        retained.rewind().unwrap();
        let mut text = String::new();
        retained.read_to_string(&mut text).unwrap();
        assert_eq!(text, "initial\n");
    }

    fn make_junction(link: &Path, target: &Path) {
        let output = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .expect("invoke Windows junction creation");
        assert!(
            output.status.success(),
            "failed to create junction: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    /// A state root relocated behind a junction: the strict opener refuses the
    /// root link, `open_resolved_root` resolves it once and writes through,
    /// and a link below the root stays refused either way.
    #[test]
    fn linked_state_root_resolves_once_and_keeps_the_inner_rule() {
        let temp = tempfile::tempdir().unwrap();
        let real = temp.path().join("real");
        std::fs::create_dir(&real).unwrap();
        let link = temp.path().join("link");
        make_junction(&link, &real);

        let relative = Path::new("state/entry.txt");
        assert!(
            WorkspaceFile::open(&link, relative, true).is_err(),
            "the strict opener must refuse a linked root"
        );

        WorkspaceFile::open_resolved_root(&link, relative, true)
            .unwrap()
            .publish(b"payload")
            .unwrap();
        assert_eq!(
            std::fs::read(real.join("state").join("entry.txt")).unwrap(),
            b"payload"
        );

        let elsewhere = temp.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        make_junction(&real.join("linked-child"), &elsewhere);
        assert!(
            WorkspaceFile::open_resolved_root(&link, Path::new("linked-child/x.txt"), true)
                .is_err(),
            "a link below the resolved root must stay refused"
        );
    }
}

#[cfg(all(not(unix), not(windows)))]
fn walk_confined_dir(
    _: &Path,
    _: Option<&Path>,
    _: impl FnMut(ConfinedDirEntry) -> io::Result<()>,
    _: impl FnMut() -> bool,
) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Confined Fleet artifact I/O is unavailable on this platform",
    ))
}

#[cfg(all(not(unix), not(windows)))]
#[derive(Debug)]
pub struct WorkspaceFile;
#[cfg(all(not(unix), not(windows)))]
impl WorkspaceFile {
    pub fn open(_: &Path, _: &Path, _: bool) -> io::Result<Self> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Confined Fleet artifact I/O is unavailable on this platform",
        ))
    }
    pub fn open_shared(workspace: &Path, relative: &Path, create: bool) -> io::Result<Self> {
        Self::open(workspace, relative, create)
    }
    pub fn open_shared_in(
        workspace: &Path,
        _: &File,
        relative: &Path,
        create: bool,
    ) -> io::Result<Self> {
        Self::open(workspace, relative, create)
    }
    pub fn open_resolved_root(workspace: &Path, relative: &Path, create: bool) -> io::Result<Self> {
        Self::open(workspace, relative, create)
    }
    pub fn sibling(&self, _: &str) -> io::Result<Self> {
        unreachable!()
    }
    pub fn open_update(&self, _: bool, _: bool) -> io::Result<File> {
        unreachable!()
    }
    pub fn open_write(&self, _: bool) -> io::Result<File> {
        unreachable!()
    }
    pub fn replace(&self, _: &[u8]) -> io::Result<()> {
        unreachable!()
    }
    pub fn replace_siblings(&self, _: &[(String, Vec<u8>)]) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    pub fn open_file(&self) -> io::Result<File> {
        unreachable!()
    }
    pub fn open_file_shared(&self) -> io::Result<File> {
        unreachable!()
    }
    pub fn publish(&self, _: &[u8]) -> io::Result<()> {
        unreachable!()
    }
    pub fn publish_from_reader(&self, _: &mut impl io::Read) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    pub fn open_delivery(workspace: &Path, relative: &Path) -> io::Result<Self> {
        Self::open(workspace, relative, false)
    }
    pub fn open_retained(&self) -> io::Result<File> {
        self.open_file()
    }
    pub fn open_retained_with_max_links(&self, _max_links: u64) -> io::Result<File> {
        self.open_retained()
    }
    pub fn identity_probe(&self) -> io::Result<File> {
        self.open_file()
    }
    pub fn identity_probe_with_max_links(&self, _max_links: u64) -> io::Result<File> {
        self.identity_probe()
    }
    pub fn publish_private_retained(&self, _: &[u8]) -> io::Result<File> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub fn publish_retained(&self, _: &[u8], _: bool) -> io::Result<File> {
        Err(io::ErrorKind::Unsupported.into())
    }
    pub fn move_opened_to_sibling(&self, _: &File, _: &Self) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    pub fn sync_parent(&self) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

pub fn same_handle(left: &File, right: &File) -> io::Result<bool> {
    same_file(left, right)
}

/// Compare already opened lock handles; a replaced lock must never create two
/// independent critical sections for the same live ledger.
pub fn same_file(left: &File, right: &File) -> io::Result<bool> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let a = left.metadata()?;
        let b = right.metadata()?;
        Ok(a.dev() == b.dev() && a.ino() == b.ino())
    }
    #[cfg(windows)]
    {
        let a = crate::path_identity::windows_file_identity(left)?;
        let b = crate::path_identity::windows_file_identity(right)?;
        Ok(a.volume == b.volume && a.index == b.index)
    }
    #[cfg(all(not(unix), not(windows)))]
    {
        let _ = (left, right);
        unreachable!()
    }
}

#[cfg(all(test, any(unix, windows)))]
mod workspace_root_tests {
    use super::*;

    #[test]
    fn workspace_file_traversal_requires_the_admitted_root() {
        let admitted = tempfile::tempdir().expect("admitted workspace");
        let other = tempfile::tempdir().expect("other workspace");
        let (root, anchor) = crate::workspace_dir::open_workspace_directory(admitted.path())
            .expect("open admitted directory");
        let other_root = other
            .path()
            .canonicalize()
            .expect("resolve other workspace");
        let relative = Path::new("subdirectory/note.txt");

        assert!(WorkspaceFile::open_shared_in(&other_root, &anchor, relative, true).is_err());
        assert!(!other_root.join("subdirectory").exists());

        let file = WorkspaceFile::open_shared_in(&root, &anchor, relative, true)
            .expect("open inside admitted root");
        file.publish(b"inside")
            .expect("publish inside admitted root");
        assert_eq!(
            std::fs::read(root.join(relative)).expect("read published file"),
            b"inside"
        );
    }
}

#[cfg(all(test, any(unix, windows)))]
#[test]
fn read_confined_dir_bounded_stops_early_and_honors_cancellation() {
    let dir = tempfile::tempdir().unwrap();
    for n in 0..32 {
        std::fs::write(dir.path().join(n.to_string()), b"").unwrap();
    }
    let mut checks = 0;
    let (entries, partial) = read_confined_dir_bounded(dir.path(), None, 2, || {
        checks += 1;
        false
    })
    .unwrap();
    assert_eq!(entries.len(), 2);
    assert!(partial);
    assert!(checks < 32);
    let full = read_confined_dir(dir.path(), None, 2).unwrap();
    assert_eq!(full.entries.len(), 2);
    assert_eq!(full.total_entries, 32);
    let mut checks = 0;
    let cancelled = read_confined_dir_bounded(dir.path(), None, 32, || {
        checks += 1;
        checks >= 5
    });
    assert!(matches!(cancelled, Err(error) if error.kind() == io::ErrorKind::Interrupted));
}
