use crate::git_guard::resolve;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
const SOCKET_FOLDERS: [&str; 5] = [
    "/run",
    "/var/run",
    "/mnt/wslg",
    "/tmp/.X11-unix",
    "/tmp/.ICE-unix",
];

#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
const SYSTEM_LINKS: [&str; 4] = [
    "/run/current-system",
    "/run/booted-system",
    "/run/opengl-driver",
    "/run/opengl-driver-32",
];

#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
const LOOKUP_FILES: [&str; 3] = ["/etc/resolv.conf", "/etc/hosts", "/etc/nsswitch.conf"];

const MAX_LINKS: usize = 40;

#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
pub(crate) const HIDDEN_VARIABLES: [&str; 11] = [
    "XDG_RUNTIME_DIR",
    "DBUS_SESSION_BUS_ADDRESS",
    "DBUS_SYSTEM_BUS_ADDRESS",
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "WAYLAND_SOCKET",
    "XAUTHORITY",
    "SSH_AUTH_SOCK",
    "SSH_AGENT_PID",
    "TMUX",
    "WSL_INTEROP",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Mount {
    Writable,
    ReadOnly,
    Empty,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct HostSockets {
    folders: BTreeSet<PathBuf>,
    sockets: BTreeSet<PathBuf>,
    links: BTreeSet<PathBuf>,
    lookup_files: Vec<PathBuf>,
}

impl HostSockets {
    #[cfg(all(target_os = "linux", not(target_env = "ohos")))]
    pub(crate) fn from_host() -> Self {
        let uid = unsafe { libc::getuid() };
        let mut folders: Vec<PathBuf> = SOCKET_FOLDERS.iter().map(PathBuf::from).collect();
        folders.push(PathBuf::from(format!("/run/user/{uid}")));
        folders.push(PathBuf::from(format!("/tmp/tmux-{uid}")));
        let mut listed = Self::list(
            &folders,
            |name| std::env::var_os(name),
            dirs::home_dir().as_deref(),
        );
        listed.links.extend(SYSTEM_LINKS.iter().map(PathBuf::from));
        listed.lookup_files = LOOKUP_FILES.iter().map(PathBuf::from).collect();
        listed
    }

    pub(crate) fn list(
        folders: &[PathBuf],
        variable: impl Fn(&str) -> Option<OsString>,
        home: Option<&Path>,
    ) -> Self {
        let folder = |path: &Path| {
            path.canonicalize()
                .ok()
                .filter(|path| path.is_dir() && path != Path::new("/"))
        };
        let mut listed: BTreeSet<PathBuf> =
            folders.iter().filter_map(|path| folder(path)).collect();
        let home = home.map(|home| home.canonicalize().unwrap_or_else(|_| home.to_path_buf()));
        listed.extend(
            variable("XDG_RUNTIME_DIR")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .and_then(|path| folder(&path))
                .filter(|path| home.as_ref().is_none_or(|home| !home.starts_with(path))),
        );

        let text = |name: &str| {
            variable(name)
                .and_then(|value| value.into_string().ok())
                .unwrap_or_default()
        };
        let mut named = vec![PathBuf::from(text("SSH_AUTH_SOCK"))];
        named.extend(text("TMUX").split(',').next().map(PathBuf::from));
        named.extend(bus_sockets(&text("DBUS_SESSION_BUS_ADDRESS")));
        let sockets = named
            .iter()
            .filter(|path| path.is_absolute())
            .filter_map(|path| path.canonicalize().ok())
            .filter(|path| is_socket(path))
            .filter(|path| !listed.iter().any(|folder| path.starts_with(folder)))
            .collect();
        let links = std::env::split_paths(&variable("PATH").unwrap_or_default())
            .filter(|entry| entry.is_absolute())
            .filter_map(|entry| resolve(&entry))
            .flat_map(|(links, _, _)| links)
            .collect();
        Self {
            folders: listed,
            sockets,
            links,
            ..Self::default()
        }
    }

    pub(crate) fn hides(&self, path: &Path) -> bool {
        self.folders.iter().any(|folder| path.starts_with(folder))
    }

    pub(crate) fn is_opened_by(&self, grant: &Path, path: &Path) -> bool {
        path.starts_with(grant) && !self.folders.iter().any(|folder| folder.starts_with(grant))
    }

    #[cfg(all(target_os = "linux", not(target_env = "ohos")))]
    pub(crate) fn retain(&mut self, keep: impl Fn(&Path) -> bool) {
        self.folders.retain(|path| keep(path));
        self.sockets.retain(|path| keep(path));
    }

    pub(crate) fn mount_args(&self, opened: &[(PathBuf, bool)], network: bool) -> Vec<String> {
        let mut mounts: BTreeSet<(&Path, Mount)> = self
            .folders
            .iter()
            .map(|folder| (folder.as_path(), Mount::Empty))
            .collect();
        mounts.extend(opened.iter().map(|(path, is_read_only)| {
            let mount = if *is_read_only {
                Mount::ReadOnly
            } else {
                Mount::Writable
            };
            (path.as_path(), mount)
        }));

        let mut args = Vec::new();
        for (path, mount) in mounts {
            match mount {
                Mount::Writable => bind(&mut args, "--bind", path, path),
                Mount::ReadOnly => bind(&mut args, "--ro-bind", path, path),
                Mount::Empty => args.extend(["--tmpfs".to_string(), spelled(path)]),
            }
        }
        let is_opened = |place: &Path| {
            opened
                .iter()
                .any(|(grant, _)| self.is_opened_by(grant, place))
        };
        let links: BTreeMap<PathBuf, PathBuf> = self
            .links
            .iter()
            .filter_map(|link| Some((place_of(link)?, link.canonicalize().ok()?)))
            .filter(|(place, target)| self.hides(place) && !is_opened(place) && !self.hides(target))
            .collect();
        for (place, target) in &links {
            bind(&mut args, "--symlink", target, place);
        }
        if network {
            for file in &self.lookup_files {
                let Some(source) = file.canonicalize().ok().filter(|path| path.is_file()) else {
                    continue;
                };
                for place in places_along(file) {
                    if self.hides(&place) {
                        bind(&mut args, "--ro-bind", &source, &place);
                    }
                }
            }
        }
        for socket in &self.sockets {
            bind(&mut args, "--ro-bind", Path::new("/dev/null"), socket);
        }
        args
    }
}

fn spelled(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn bind(args: &mut Vec<String>, flag: &str, source: &Path, place: &Path) {
    args.extend([flag.to_string(), spelled(source), spelled(place)]);
}

fn place_of(path: &Path) -> Option<PathBuf> {
    Some(path.parent()?.canonicalize().ok()?.join(path.file_name()?))
}

fn places_along(path: &Path) -> Vec<PathBuf> {
    let mut places = Vec::new();
    let mut next = place_of(path);
    while let Some(place) = next.filter(|_| places.len() < MAX_LINKS) {
        next = std::fs::read_link(&place)
            .ok()
            .and_then(|target| place_of(&place.parent()?.join(target)));
        places.push(place);
    }
    places
}

fn bus_sockets(address: &str) -> Vec<PathBuf> {
    address
        .split(';')
        .filter_map(|entry| entry.strip_prefix("unix:"))
        .flat_map(|options| options.split(','))
        .filter_map(|option| option.strip_prefix("path="))
        .map(PathBuf::from)
        .collect()
}

fn is_socket(path: &Path) -> bool {
    use std::os::unix::fs::FileTypeExt;
    std::fs::metadata(path).is_ok_and(|metadata| metadata.file_type().is_socket())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::os::unix::net::UnixListener;

    fn fixture() -> (tempfile::TempDir, PathBuf) {
        let temp = tempfile::Builder::new()
            .prefix("cw")
            .tempdir_in("/tmp")
            .expect("tempdir");
        let root = temp.path().canonicalize().expect("canonical");
        (temp, root)
    }

    fn folder(path: PathBuf) -> PathBuf {
        std::fs::create_dir_all(&path).expect("folder");
        path
    }

    fn at(args: &[String], expected: &[&str]) -> Option<usize> {
        args.windows(expected.len())
            .position(|part| part == expected)
    }

    #[test]
    fn service_folders_are_empty_and_granted_folders_come_back_in_order() {
        let (_temp, root) = fixture();
        let run = folder(root.join("run"));
        let session = folder(run.join("user/7"));
        let users = run.join("user");
        let project = folder(session.join("project"));
        let docs = folder(project.join("docs"));
        let sockets = HostSockets::list(
            std::slice::from_ref(&run),
            |name| (name == "XDG_RUNTIME_DIR").then(|| session.clone().into_os_string()),
            None,
        );
        assert!(sockets.hides(&project));
        assert!(!sockets.hides(&root));
        assert!(sockets.is_opened_by(&project, &docs));
        for wide in [&root, &run, &users, &session] {
            assert!(!sockets.is_opened_by(wide, &project), "{}", wide.display());
        }

        let args = sockets.mount_args(
            &[
                (docs.clone(), true),
                (project.clone(), false),
                (session.clone(), false),
                (users.clone(), false),
            ],
            false,
        );
        let [run, users, session, project, docs] =
            [&run, &users, &session, &project, &docs].map(|path| spelled(path));
        let order = [
            at(&args, &["--tmpfs", &run]),
            at(&args, &["--bind", &users, &users]),
            at(&args, &["--bind", &session, &session]),
            at(&args, &["--tmpfs", &session]),
            at(&args, &["--bind", &project, &project]),
            at(&args, &["--ro-bind", &docs, &docs]),
        ];
        assert!(order.iter().all(Option::is_some), "{args:?}");
        assert!(order.is_sorted(), "{args:?}");
    }

    #[test]
    fn lookup_files_follow_the_network_and_system_links_always_stay() {
        let (_temp, root) = fixture();
        let run = folder(root.join("run"));
        let etc = folder(root.join("etc"));
        let store = folder(root.join("store/system"));
        folder(run.join("resolve"));
        std::fs::write(run.join("resolve/stub.conf"), "nameserver 127.0.0.53\n").expect("stub");
        symlink("resolve/stub.conf", run.join("resolv.conf")).expect("inner link");
        symlink("../run/resolv.conf", etc.join("resolv.conf")).expect("outer link");
        symlink(&store, run.join("current-system")).expect("system link");
        symlink(run.join("resolve"), run.join("inside")).expect("inside link");
        let sockets = HostSockets {
            links: BTreeSet::from([run.join("current-system"), run.join("inside")]),
            lookup_files: vec![etc.join("resolv.conf"), etc.join("absent")],
            ..HostSockets::list(std::slice::from_ref(&run), |_| None, None)
        };
        let stub = spelled(&run.join("resolve/stub.conf"));
        let link = spelled(&run.join("resolv.conf"));
        let system = spelled(&run.join("current-system"));

        let offline = sockets.mount_args(&[], false);
        assert_eq!(at(&offline, &["--tmpfs", &spelled(&run)]), Some(0));
        assert_eq!(
            at(&offline, &["--symlink", &spelled(&store), &system]),
            Some(2)
        );
        assert_eq!(offline.len(), 5, "{offline:?}");
        let online = sockets.mount_args(&[], true);
        assert!(
            at(&online, &["--ro-bind", &stub, &link]).is_some(),
            "{online:?}"
        );
        assert!(
            at(&online, &["--ro-bind", &stub, &stub]).is_some(),
            "{online:?}"
        );
        assert_eq!(online.len(), offline.len() + 6, "{online:?}");
    }

    #[test]
    fn tools_reached_through_a_link_in_a_service_folder_stay_on_the_path() {
        let (_temp, root) = fixture();
        let run = folder(root.join("run"));
        let shells = folder(run.join("shells"));
        let project = folder(run.join("project"));
        let version = folder(root.join("versions/one"));
        folder(version.join("bin"));
        folder(shells.join("private/bin"));
        symlink(&version, shells.join("7")).expect("tool link");
        symlink(shells.join("private"), shells.join("8")).expect("inner link");
        symlink(&version, project.join("tools")).expect("granted link");
        let path = std::env::join_paths([
            shells.join("7/bin"),
            shells.join("7/bin"),
            shells.join("8/bin"),
            shells.join("private/bin"),
            project.join("tools/bin"),
        ])
        .expect("path");
        let sockets = HostSockets::list(
            std::slice::from_ref(&run),
            |name| (name == "PATH").then(|| path.clone()),
            None,
        );
        let args = sockets.mount_args(&[(project.clone(), true)], false);
        let [run, project, version, link] =
            [&run, &project, &version, &shells.join("7")].map(|path| spelled(path));
        assert_eq!(
            args,
            [
                "--tmpfs",
                &run,
                "--ro-bind",
                &project,
                &project,
                "--symlink",
                &version,
                &link
            ]
        );
    }

    #[test]
    fn sockets_named_by_the_environment_are_covered_where_they_are() {
        let (_temp, root) = fixture();
        let run = folder(root.join("run"));
        let agent = root.join("agent");
        let bus = root.join("bus");
        let inner = run.join("inner");
        let _listeners =
            [&agent, &bus, &inner].map(|path| UnixListener::bind(path).expect("socket"));
        std::fs::write(root.join("plain"), "x").expect("file");
        let list = |agent: PathBuf| {
            HostSockets::list(
                std::slice::from_ref(&run),
                |name| match name {
                    "SSH_AUTH_SOCK" => Some(agent.clone().into_os_string()),
                    "TMUX" => Some(format!("{},1,0", inner.display()).into()),
                    "DBUS_SESSION_BUS_ADDRESS" => {
                        Some(format!("tcp:host=x;unix:path={},guid=1", bus.display()).into())
                    }
                    _ => None,
                },
                None,
            )
        };
        assert_eq!(
            list(agent.clone()).sockets,
            BTreeSet::from([agent, bus.clone()])
        );
        assert_eq!(list(root.join("plain")).sockets, BTreeSet::from([bus]));
    }

    #[test]
    fn a_runtime_directory_around_the_home_folder_is_not_hidden() {
        let (_temp, root) = fixture();
        let home = folder(root.join("home"));
        let list = |runtime: &Path| {
            HostSockets::list(
                &[],
                |name| (name == "XDG_RUNTIME_DIR").then(|| runtime.as_os_str().to_owned()),
                Some(&home),
            )
        };
        assert_eq!(list(&root), HostSockets::default());
        assert_eq!(list(&home), HostSockets::default());
        assert_eq!(list(Path::new("relative")), HostSockets::default());
        assert!(list(&folder(home.join(".run"))).hides(&home.join(".run/bus")));
    }
}
