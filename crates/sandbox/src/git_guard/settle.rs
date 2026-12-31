use super::access::{Sight, second_look};
use super::{Path, PathBuf, fs, says_gone, shown};
use crate::policy::WritableRoot;
use std::ffi::OsStr;
use std::io::ErrorKind;
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(1);

pub(crate) fn materialize_hooks(roots: &mut [WritableRoot]) {
    for root in roots {
        let absent = std::mem::take(&mut root.git.absent);
        for path in absent {
            if materialize_hooks_dir(&path) {
                root.git.read_only.push(path);
            } else {
                root.git.absent.push(path);
            }
        }
    }
}

fn materialize_hooks_dir(path: &Path) -> bool {
    if path.file_name() != Some(OsStr::new("hooks")) || !path.parent().is_some_and(Path::is_dir) {
        return false;
    }
    match fs::create_dir(path) {
        Ok(()) => true,
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir())
        }
        Err(_) => false,
    }
}

pub(crate) fn settled_roots(
    mut find: impl FnMut() -> Vec<WritableRoot>,
) -> Result<Vec<WritableRoot>, String> {
    let until = Instant::now() + PATIENCE;
    loop {
        let mut roots = find();
        let Some(hidden) = settle(&mut roots) else {
            return Ok(roots);
        };
        if Instant::now() >= until {
            return Err(format!(
                "Codewhale could not see {} while it set up the sandbox, so nothing was run. Try again when no other command is changing the permissions of its folders",
                shown(&hidden)
            ));
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

pub(super) fn settle(roots: &mut Vec<WritableRoot>) -> Option<PathBuf> {
    let writable: Vec<PathBuf> = roots
        .iter()
        .map(|root| crate::policy::canonical_or_self(&root.root))
        .collect();
    let closed: Vec<PathBuf> = roots
        .iter()
        .flat_map(|root| root.git.closed.iter().cloned())
        .collect();
    let look_again = |path: &Path| {
        if closed.iter().any(|closed| path.starts_with(closed)) {
            return Sight::OutOfReach;
        }
        second_look(path, |path| {
            writable.iter().any(|root| path.starts_with(root))
        })
    };
    let mut hidden = None;
    roots.retain(|root| match root.root.canonicalize() {
        Err(error) if !says_gone(&error) => match look_again(&root.root) {
            Sight::Hidden(_) => {
                hidden = Some(root.root.clone());
                true
            }
            Sight::Gone | Sight::OutOfReach => false,
        },
        _ => true,
    });
    for root in roots {
        let git = &mut root.git;
        hidden = hidden.or_else(|| git.unclear.first().cloned());
        for path in std::mem::take(&mut git.read_only) {
            let found = fs::symlink_metadata(&path);
            match place(&path, found, look_again) {
                Place::Mounted => git.read_only.push(path),
                Place::Link(target) => git.links.push((path, target)),
                Place::Absent => git.absent.push(path),
                Place::OutOfReach => {}
                Place::Hidden => hidden = Some(path),
            }
        }
        git.pinned.retain(|path| match fs::symlink_metadata(path) {
            Ok(metadata) => metadata.is_dir(),
            Err(error) if says_gone(&error) => false,
            Err(_) if look_again(path) == Sight::OutOfReach => false,
            Err(_) => {
                hidden = Some(path.clone());
                true
            }
        });
        for path in &root.read_only_subpaths {
            if let Err(error) = fs::symlink_metadata(path)
                && !says_gone(&error)
                && look_again(path) != Sight::OutOfReach
            {
                hidden = Some(path.clone());
            }
        }
    }
    hidden
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Place {
    Mounted,
    Link(PathBuf),
    Absent,
    OutOfReach,
    Hidden,
}

pub(super) fn place(
    path: &Path,
    found: std::io::Result<fs::Metadata>,
    look_again: impl Fn(&Path) -> Sight,
) -> Place {
    match found {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            fs::read_link(path).map_or(Place::Hidden, Place::Link)
        }
        Ok(_) => Place::Mounted,
        Err(error) if says_gone(&error) => Place::Absent,
        Err(_) => match look_again(path) {
            Sight::OutOfReach => Place::OutOfReach,
            Sight::Gone if fs::symlink_metadata(path).is_err_and(|error| says_gone(&error)) => {
                Place::Absent
            }
            Sight::Gone | Sight::Hidden(_) => Place::Hidden,
        },
    }
}
