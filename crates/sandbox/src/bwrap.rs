//! Bubblewrap (bwrap) passthrough for Linux sandbox (#2184).
//!
//! Bubblewrap is a setuid-less container runtime used by Flatpak and other
//! projects. It creates a new mount namespace with configurable bind mounts,
//! providing filesystem isolation without requiring root privileges.
//!
//! # How it works
//!
//! When `/usr/bin/bwrap` actually works — it is executable AND it can create
//! its namespaces on this host — sandboxed exec_shell commands are routed
//! through it by default. `prefer_bwrap = false` in the config opts out and
//! leaves Linux commands unwrapped; the posture then reports policy-only.
//! The bwrap invocation looks like:
//!
//! ```text
//! bwrap \
//!   --unshare-all \
//!   --ro-bind / / \
//!   --dev /dev \
//!   --proc /proc \
//!   --tmpfs /tmp \
//!   --bind <writable-root> <writable-root> \
//!   --chdir <cwd> \
//!   -- <program> <args>
//! ```
//!
//! This creates a read-only view of the entire filesystem with write access
//! limited to the policy-derived writable roots. Policies that allow network
//! access add `--share-net` after `--unshare-all`. A private `/dev` and
//! `/proc` plus a tmpfs `/tmp` keep standard toolchain expectations working
//! (#5410); user-configured extra roots and device nodes append after them.
//! The read deny-list masks go last; exceptions inside a masked directory
//! (`SandboxManager::set_denied_read_exceptions`) are bound again after them.
//!
//! The extension host (`extension_host::supervisor`) launches through this
//! builder whenever bubblewrap works, without the `prefer_bwrap` opt-in; it
//! probes the finished command first and reports the host as unsandboxed,
//! with bwrap's own error, when it does not run.
//!
//! # Important
//!
//! We do NOT vendor bwrap. The user must install it themselves:
//!
//! - Ubuntu/Debian: `apt install bubblewrap`
//! - Fedora: `dnf install bubblewrap`
//! - Arch: `pacman -S bubblewrap`
//!
//! If bwrap is missing, Codewhale reports no Linux OS sandbox and runs the
//! command without an OS wrapper (that is the documented no-launcher
//! fallback). If bwrap is installed but cannot run (e.g. user namespaces are
//! restricted, as on Ubuntu 24.04 with
//! `kernel.apparmor_restrict_unprivileged_userns`), a workspace-write posture
//! refuses the command instead of running it unwrapped: the launcher failed,
//! it was not missing. Read-only keeps its existing engine-side enforcement
//! rule. Neither path is ever labeled sandboxed.

#[cfg(target_os = "linux")]
use super::policy::{
    DEFAULT_DENY_GLOBS, SandboxOverlay, SandboxPolicy, WritableRoot, expand_deny_globs_in_workspace,
};
#[cfg(target_os = "linux")]
use std::collections::BTreeSet;
#[cfg(target_os = "linux")]
use std::path::{Path, PathBuf};

/// Crate-visible wrapper over [`existing_directory`] so the sandbox module's
/// `BwrapMountExtensions::resolve` applies the same canonicalize + is_dir
/// rule to user-configured read-only roots (#5410).
#[cfg(target_os = "linux")]
pub(crate) fn existing_directory_shim(path: &Path) -> Option<PathBuf> {
    existing_directory(path)
}

/// Canonical path to the bubblewrap binary.
#[cfg(target_os = "linux")]
pub const BWRAP_PATH: &str = "/usr/bin/bwrap";

pub(super) fn spawn<T: Send + 'static>(
    launch: impl FnOnce() -> T + Send + 'static,
) -> std::io::Result<T> {
    use std::sync::{LazyLock, mpsc};
    type Launch = Box<dyn FnOnce() + Send>;
    static SPAWNER: LazyLock<std::io::Result<mpsc::Sender<Launch>>> = LazyLock::new(|| {
        let (sender, receiver) = mpsc::channel::<Launch>();
        std::thread::Builder::new()
            .name("codewhale-sandbox-spawner".into())
            .spawn(move || {
                for launch in receiver {
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(launch));
                }
            })?;
        Ok(sender)
    });
    let spawner = SPAWNER
        .as_ref()
        .map_err(|error| std::io::Error::new(error.kind(), error.to_string()))?;
    let (sender, receiver) = mpsc::sync_channel(1);
    spawner
        .send(Box::new(move || {
            let _ = sender.send(launch());
        }))
        .map_err(|_| std::io::Error::other("sandbox spawner stopped"))?;
    receiver
        .recv()
        .map_err(|_| std::io::Error::other("sandbox spawn did not return"))
}

/// How long the availability probe may take. A working bwrap runs a wrapped
/// `/bin/true` in well under a second, even on a loaded host.
#[cfg(target_os = "linux")]
const PROBE_DEADLINE: std::time::Duration = std::time::Duration::from_secs(10);

/// How the configured bubblewrap launcher resolved on this host.
///
/// `Failed` is deliberately distinct from `NotInstalled`. A host without a
/// launcher keeps the documented policy-only fallback, while a launcher that
/// is installed but cannot start a confined child is a broken dependency:
/// postures that promise filesystem/network enforcement must refuse rather
/// than silently run the command on the host.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg(target_os = "linux")]
enum ProbeOutcome {
    /// The installed launcher ran the wrapped probe successfully.
    Available,
    /// `/usr/bin/bwrap` is not installed on this host.
    NotInstalled,
    /// `/usr/bin/bwrap` is installed but cannot start a confined child here.
    /// The payload names what the probe observed.
    Failed(String),
}

/// The cached probe outcome for this process.
#[cfg(target_os = "linux")]
fn outcome() -> &'static ProbeOutcome {
    static VERDICT: std::sync::OnceLock<ProbeOutcome> = std::sync::OnceLock::new();
    VERDICT.get_or_init(|| probe_at(std::path::Path::new(BWRAP_PATH)))
}

/// Why an installed launcher cannot start a confined child here, if that is
/// the case.
///
/// `None` means there is no failure to report: the launcher works, or it is
/// not installed at all, so the documented no-launcher fallback applies. A
/// caller that requires the sandbox must not treat the two as the same
/// question.
#[cfg(target_os = "linux")]
pub(crate) fn probe_failure() -> Option<&'static str> {
    match outcome() {
        ProbeOutcome::Failed(reason) => Some(reason.as_str()),
        ProbeOutcome::Available | ProbeOutcome::NotInstalled => None,
    }
}

/// Whether bwrap is executable AND can actually confine a child here.
///
/// The exec bit alone lies on hosts where user namespaces are restricted:
/// bwrap starts but cannot create the sandbox, so every wrapped command
/// would fail instead of running unsandboxed. The check therefore runs a
/// real wrapped `/bin/true` once, built by [`build_bwrap_command`] itself so
/// the probe covers the same argument shape the real path uses, and caches
/// the verdict for the process.
#[cfg(target_os = "linux")]
pub fn is_available() -> bool {
    matches!(outcome(), ProbeOutcome::Available)
}

/// Probe one launcher path. Split out from [`outcome`] so the three verdicts
/// can be exercised without writing to `/usr/bin`.
#[cfg(target_os = "linux")]
fn probe_at(launcher: &std::path::Path) -> ProbeOutcome {
    use std::io::Read as _;
    use std::os::unix::fs::PermissionsExt as _;
    use wait_timeout::ChildExt as _;

    match std::fs::metadata(launcher) {
        Ok(metadata) => {
            if !metadata.is_file() || metadata.permissions().mode() & 0o111 == 0 {
                return ProbeOutcome::Failed(format!(
                    "{} is not an executable file",
                    launcher.display()
                ));
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return ProbeOutcome::NotInstalled;
        }
        Err(error) => {
            return ProbeOutcome::Failed(format!(
                "{} cannot be inspected: {error}",
                launcher.display()
            ));
        }
    }

    let mut command = build_bwrap_command(
        std::path::Path::new("/"),
        "/bin/true",
        &[],
        &[],
        false,
        &crate::BwrapMountExtensions::default(),
        &[],
        &[],
    );
    if let Some(program) = command.first_mut() {
        *program = launcher.to_string_lossy().into_owned();
    }
    let Some((program, args)) = command.split_first() else {
        return ProbeOutcome::Failed(format!(
            "{} produced an empty launcher command",
            launcher.display()
        ));
    };
    let mut child = match std::process::Command::new(program)
        .args(args)
        .env_clear()
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            return ProbeOutcome::Failed(format!(
                "{} could not start: {error}",
                launcher.display()
            ));
        }
    };
    let status = match child.wait_timeout(PROBE_DEADLINE) {
        Ok(Some(status)) => status,
        _ => {
            let _ = child.kill();
            let _ = child.wait();
            return ProbeOutcome::Failed(format!(
                "{} did not finish its probe within {}s",
                launcher.display(),
                PROBE_DEADLINE.as_secs()
            ));
        }
    };
    if status.success() {
        return ProbeOutcome::Available;
    }
    let mut stderr = String::new();
    if let Some(mut pipe) = child.stderr.take() {
        let _ = pipe.read_to_string(&mut stderr);
    }
    let reason = super::bwrap_setup_failure(&stderr)
        .or_else(|| stderr.lines().map(str::trim).find(|line| !line.is_empty()))
        .map_or_else(|| format!("exit status {status}"), str::to_string);
    ProbeOutcome::Failed(format!(
        "{} could not create a sandbox here: {}",
        launcher.display(),
        reason.chars().take(400).collect::<String>()
    ))
}

#[cfg(target_os = "linux")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchIdentity {
    pub uid: u32,
    pub gids: Vec<u32>,
}

#[cfg(target_os = "linux")]
impl LaunchIdentity {
    fn can_search(&self, dir: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        let Ok(metadata) = std::fs::metadata(dir) else {
            return false;
        };
        if self.uid == 0 {
            return true;
        }
        let mode = metadata.mode();
        if metadata.uid() == self.uid {
            mode & 0o100 != 0
        } else if self.gids.contains(&metadata.gid()) {
            mode & 0o010 != 0
        } else {
            mode & 0o001 != 0
        }
    }

    pub(crate) fn reaches(&self, path: &Path) -> bool {
        path.ancestors().skip(1).all(|dir| self.can_search(dir))
    }

    pub(crate) fn mask_target(&self, path: &Path) -> PathBuf {
        let mut ancestors: Vec<&Path> = path.ancestors().skip(1).collect();
        ancestors.reverse();
        ancestors
            .into_iter()
            .find(|dir| *dir != Path::new("/") && !self.can_search(dir))
            .map_or_else(|| path.to_path_buf(), Path::to_path_buf)
    }

    fn parse(output: &str) -> Option<Self> {
        let mut lines = output.lines();
        let uid = lines.next()?.trim().parse().ok()?;
        let gids = lines
            .next()?
            .split_whitespace()
            .map(str::parse)
            .collect::<Result<Vec<u32>, _>>()
            .ok()?;
        Some(Self { uid, gids })
    }
}

#[cfg(target_os = "linux")]
fn run_probe(argv: &[String]) -> Result<String, String> {
    use std::io::Read as _;
    use wait_timeout::ChildExt as _;
    let (program, args) = argv
        .split_first()
        .ok_or_else(|| "empty probe command".to_string())?;
    let mut child = std::process::Command::new(program)
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|error| format!("{program} could not start: {error}"))?;
    let status = match child.wait_timeout(PROBE_DEADLINE) {
        Ok(Some(status)) => status,
        _ => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "{program} did not finish within {}s",
                PROBE_DEADLINE.as_secs()
            ));
        }
    };
    let mut stdout = String::new();
    let mut stderr = String::new();
    if let Some(mut pipe) = child.stdout.take() {
        let _ = pipe.read_to_string(&mut stdout);
    }
    if let Some(mut pipe) = child.stderr.take() {
        let _ = pipe.read_to_string(&mut stderr);
    }
    if status.success() {
        return Ok(stdout);
    }
    let reason = super::bwrap_setup_failure(&stderr)
        .or_else(|| stderr.lines().map(str::trim).find(|line| !line.is_empty()))
        .map_or_else(|| format!("{program} exited with {status}"), str::to_string);
    Err(reason.chars().take(400).collect())
}

#[cfg(target_os = "linux")]
pub fn probe_launcher(
    launcher: &[String],
    denied_read_subpaths: &[PathBuf],
) -> Result<LaunchIdentity, String> {
    use std::collections::HashMap;
    use std::sync::{LazyLock, Mutex};
    type Key = (Vec<String>, Vec<PathBuf>);
    static READY: LazyLock<Mutex<HashMap<Key, LaunchIdentity>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    let key = (launcher.to_vec(), denied_read_subpaths.to_vec());
    if let Some(identity) = READY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&key)
    {
        return Ok(identity.clone());
    }
    if !is_executable(Path::new(BWRAP_PATH)) {
        return Err(format!("{BWRAP_PATH} is not installed"));
    }
    let mut id_command = launcher.to_vec();
    id_command.extend(["/bin/sh", "-c", "id -u && id -G"].map(str::to_string));
    let identity = LaunchIdentity::parse(&run_probe(&id_command)?)
        .ok_or_else(|| "the launcher did not report its user and groups".to_string())?;
    let mut bwrap_command = launcher.to_vec();
    bwrap_command.extend(build_bwrap_command_with_read_paths(
        Path::new("/"),
        "/bin/true",
        &[],
        &[],
        false,
        &crate::BwrapMountExtensions::default(),
        denied_read_subpaths,
        &[],
        None,
        Some(&identity),
    ));
    run_probe(&bwrap_command)?;
    READY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(key, identity.clone());
    Ok(identity)
}

#[cfg(target_os = "linux")]
pub(crate) fn is_executable(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;

    std::fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

#[cfg(not(target_os = "linux"))]
pub fn is_available() -> bool {
    false
}

/// Build a bwrap command that wraps the given program and arguments.
///
/// The returned command vector is suitable for use as `ExecEnv.command` —
/// it replaces the normal program+args with a bwrap invocation that sets
/// up a read-only root filesystem with write access only to the specified
/// policy roots.
///
/// # Arguments
///
/// - `cwd` — working directory and sandbox chdir target
/// - `program` — the program to run inside the container
/// - `args` — arguments to pass to the program
/// - `writable_roots` — policy-derived directories to remount read-write
/// - `network_access` — whether to retain the caller's network namespace
/// - `extensions` — user-configured extra read-only roots and writable
///   device nodes (#5410); skipped when they do not exist on the host
///
/// # Returns
///
/// A `Vec<String>` representing the full bwrap invocation.
#[cfg(target_os = "linux")]
#[expect(clippy::too_many_arguments)]
pub fn build_bwrap_command(
    cwd: &std::path::Path,
    program: &str,
    args: &[String],
    writable_roots: &[WritableRoot],
    network_access: bool,
    extensions: &crate::BwrapMountExtensions,
    denied_read_subpaths: &[std::path::PathBuf],
    denied_read_exceptions: &[std::path::PathBuf],
) -> Vec<String> {
    build_bwrap_command_with_read_paths(
        cwd,
        program,
        args,
        writable_roots,
        network_access,
        extensions,
        denied_read_subpaths,
        denied_read_exceptions,
        None,
        None,
    )
}

#[cfg(target_os = "linux")]
#[expect(clippy::too_many_arguments)]
pub(crate) fn build_bwrap_command_with_read_paths(
    cwd: &std::path::Path,
    program: &str,
    args: &[String],
    writable_roots: &[WritableRoot],
    network_access: bool,
    extensions: &crate::BwrapMountExtensions,
    denied_read_subpaths: &[std::path::PathBuf],
    denied_read_exceptions: &[std::path::PathBuf],
    readable_paths: Option<&[PathBuf]>,
    launch_identity: Option<&LaunchIdentity>,
) -> Vec<String> {
    let reachable = |path: &PathBuf| launch_identity.is_none_or(|identity| identity.reaches(path));
    let caller_policy = if writable_roots.is_empty() {
        SandboxPolicy::ReadOnly { network_access }
    } else {
        SandboxPolicy::WorkspaceWrite {
            writable_roots: vec![],
            network_access,
            exclude_tmpdir: false,
            exclude_slash_tmp: false,
        }
    };
    let overlay = SandboxOverlay::load_from_workspace(cwd).ok().flatten();
    let resolved_overlay = overlay
        .as_ref()
        .map(|raw| caller_policy.apply_workspace_overlay(raw, cwd));
    let effective_network_access = match &resolved_overlay {
        Some(resolved) => network_access && resolved.policy.has_network_access(),
        None => network_access,
    };
    let (mut writable_mounts, mut read_only_mounts) = safe_mounts(writable_roots);
    let (mut extra_read_only, mut device_mounts) = extensions.resolve();
    let mut effective_denied: Vec<PathBuf> = denied_read_subpaths.to_vec();
    let default_globs: Vec<String> = DEFAULT_DENY_GLOBS
        .iter()
        .map(|glob| (*glob).to_string())
        .collect();
    let deny_globs: &[String] = match &resolved_overlay {
        Some(resolved) => &resolved.deny_globs,
        None => &default_globs,
    };
    for denied in expand_deny_globs_in_workspace(deny_globs, cwd) {
        if (launch_identity.is_none() || reachable(&denied)) && !effective_denied.contains(&denied)
        {
            effective_denied.push(denied);
        }
    }
    if let Some(resolved) = &resolved_overlay {
        if !writable_roots.is_empty()
            && let SandboxPolicy::WorkspaceWrite {
                writable_roots: overlay_rw,
                ..
            } = &resolved.policy
        {
            for root in overlay_rw {
                if let Some(canonical) = safe_existing_directory(root)
                    && !writable_mounts.contains(&canonical)
                {
                    writable_mounts.push(canonical);
                }
            }
        }
        if matches!(resolved.policy, SandboxPolicy::ReadOnly { .. }) {
            writable_mounts.clear();
            read_only_mounts.clear();
        }
        for ro_path in &resolved.read_only_paths {
            if ro_path.exists() {
                let canonical = super::policy::canonical_or_self(ro_path);
                if canonical != Path::new("/") && !extra_read_only.contains(&canonical) {
                    extra_read_only.push(canonical);
                }
            }
        }
    }
    writable_mounts.retain(reachable);
    read_only_mounts.retain(reachable);
    extra_read_only.retain(reachable);
    device_mounts.retain(reachable);
    let readable_paths: Option<Vec<PathBuf>> = readable_paths.map(|paths| {
        paths
            .iter()
            .filter(|path| reachable(path))
            .cloned()
            .collect()
    });
    let mut cmd: Vec<String> =
        Vec::with_capacity(10 + args.len() + 3 * (writable_mounts.len() + read_only_mounts.len()));

    cmd.push(BWRAP_PATH.to_string());

    // Isolate every supported namespace by default. `--share-net` selectively
    // retains only the network namespace when the resolved policy allows it.
    cmd.push("--unshare-all".to_string());
    if effective_network_access {
        cmd.push("--share-net".to_string());
    }
    // Tie the sandbox to the outer bwrap process: if it is killed (the TUI's
    // parent-death cleanup, a group kill), bwrap's PID-namespace init dies
    // too and takes every process in the sandbox with it (#6654).
    cmd.push("--die-with-parent".to_string());

    let mut synthetic_roots: Vec<PathBuf> = if readable_paths.is_some() {
        vec![PathBuf::from("/dev"), PathBuf::from("/")]
    } else {
        Vec::new()
    };

    if readable_paths.is_none() {
        cmd.push("--ro-bind".to_string());
        cmd.push("/".to_string());
        cmd.push("/".to_string());
    }

    // Standard container essentials (#5410): a private `/dev` (so device
    // nodes exist fresh and writable — `>/dev/null` under the read-only
    // root bind is EROFS without this), `/proc`, and a writable isolated
    // `/tmp` for toolchain scratch space.
    cmd.push("--dev".to_string());
    cmd.push("/dev".to_string());
    cmd.push("--proc".to_string());
    cmd.push("/proc".to_string());
    cmd.push("--tmpfs".to_string());
    cmd.push("/tmp".to_string());

    if let Some(paths) = &readable_paths {
        for path in paths {
            synthetic_roots.retain(|root| !root.starts_with(path));
            cmd.push("--ro-bind".to_string());
            cmd.push(path.to_string_lossy().into_owned());
            cmd.push(path.to_string_lossy().into_owned());
        }
    }

    // User-configured writable device nodes (#5410), e.g. a host `/dev/null`
    // when the caller needs the host's, not the fresh private one.
    for device in device_mounts {
        synthetic_roots.retain(|root| !root.starts_with(&device));
        let device = device.to_string_lossy().into_owned();
        cmd.push("--dev-bind".to_string());
        cmd.push(device.clone());
        cmd.push(device);
    }

    let mut policy_mounts: Vec<(&Path, bool)> = writable_mounts
        .iter()
        .map(|root| (root.as_path(), false))
        .chain(read_only_mounts.iter().map(|root| (root.as_path(), true)))
        .collect();
    policy_mounts.sort_unstable();
    for (root, is_read_only) in policy_mounts {
        synthetic_roots.retain(|synthetic| !synthetic.starts_with(root));
        let flag = if is_read_only { "--ro-bind" } else { "--bind" };
        let root = root.to_string_lossy().into_owned();
        cmd.push(flag.to_string());
        cmd.push(root.clone());
        cmd.push(root);
    }

    // User-configured extra read-only roots (#5410) apply last so they can
    // narrow (re-mount read-only over) any earlier writable bind if the
    // user explicitly lists a path the policy made writable.
    for root in extra_read_only {
        synthetic_roots.retain(|synthetic| !synthetic.starts_with(&root));
        let root = root.to_string_lossy().into_owned();
        cmd.push("--ro-bind".to_string());
        cmd.push(root.clone());
        cmd.push(root);
    }

    // Opt-in read deny-list (S1, #5568), applied after every bind so nothing
    // re-exposes a denied path: an existing directory is masked with an empty
    // tmpfs, an existing file with a bind of /dev/null. Non-existent paths
    // are skipped — there is nothing to deny.
    let mut lifted_masks: Vec<PathBuf> = Vec::new();
    for denied in &effective_denied {
        let resolved = std::fs::canonicalize(denied).ok();
        let lifted = launch_identity.and_then(|identity| {
            let resolved = resolved.as_ref()?;
            let target = identity.mask_target(resolved);
            (target != *resolved).then_some(target)
        });
        match lifted {
            Some(target) if lifted_masks.contains(&target) => {}
            Some(target) => {
                synthetic_roots.retain(|synthetic| !synthetic.starts_with(&target));
                cmd.push("--tmpfs".to_string());
                cmd.push(target.to_string_lossy().into_owned());
                lifted_masks.push(target);
            }
            None => {
                if let Some(resolved) = resolved.as_ref() {
                    synthetic_roots.retain(|synthetic| !synthetic.starts_with(resolved));
                }
                cmd.extend(super::bwrap_mask_args(denied));
            }
        }
    }

    // Exceptions inside a masked directory (the extension host's own files
    // and plugin code under a Codewhale home it denies whole) are bound again
    // after the masks, then any denied path inside them is masked again.
    cmd.extend(super::bwrap_exception_args(
        &effective_denied,
        denied_read_exceptions,
        &writable_mounts,
    ));

    for synthetic in synthetic_roots {
        cmd.push("--remount-ro".to_string());
        cmd.push(synthetic.to_string_lossy().into_owned());
    }

    // Change to the working directory inside the container.
    let cwd_str = cwd.to_string_lossy().to_string();
    cmd.push("--chdir".to_string());
    cmd.push(cwd_str);

    // Separator between bwrap args and the command to run.
    cmd.push("--".to_string());

    // The actual program and its arguments.
    cmd.push(program.to_string());
    cmd.extend(args.iter().cloned());

    cmd
}

#[cfg(target_os = "linux")]
fn safe_mounts(writable_roots: &[WritableRoot]) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut writable = BTreeSet::new();
    let mut read_only = BTreeSet::new();

    for root in writable_roots {
        let Some(canonical_root) = safe_existing_directory(&root.root) else {
            continue;
        };
        writable.insert(canonical_root.clone());

        for exception in &root.read_only_subpaths {
            let Some(canonical_exception) = exception.canonicalize().ok() else {
                continue;
            };
            if canonical_exception.starts_with(&canonical_root) {
                read_only.insert(canonical_exception);
            }
        }
    }

    (
        writable.into_iter().collect(),
        read_only.into_iter().collect(),
    )
}

#[cfg(target_os = "linux")]
fn safe_existing_directory(path: &Path) -> Option<PathBuf> {
    let canonical = existing_directory(path)?;
    (canonical != Path::new("/")).then_some(canonical)
}

#[cfg(target_os = "linux")]
fn existing_directory(path: &Path) -> Option<PathBuf> {
    let canonical = path.canonicalize().ok()?;
    canonical.is_dir().then_some(canonical)
}

#[cfg(target_os = "linux")]
fn stderr_matches_erofs(stderr: &str, localized_erofs: Option<&str>) -> bool {
    stderr.contains("Read-only file system")
        || localized_erofs.is_some_and(|msg| !msg.is_empty() && stderr.contains(msg))
}

#[cfg(target_os = "linux")]
pub(crate) fn is_erofs_stderr(stderr: &str) -> bool {
    let localized = super::localized_errno_message(libc::EROFS);
    stderr_matches_erofs(stderr, localized.as_deref())
}

#[cfg(target_os = "linux")]
fn detect_denial_with_localized(
    exit_code: i32,
    stderr: &str,
    localized_erofs: Option<&str>,
) -> bool {
    exit_code != 0
        && (super::bwrap_setup_failure(stderr).is_some()
            || stderr_matches_erofs(stderr, localized_erofs))
}

/// Detect a failure attributable to the bubblewrap boundary.
#[cfg(target_os = "linux")]
pub fn detect_denial(exit_code: i32, stderr: &str) -> bool {
    let localized = super::localized_errno_message(libc::EROFS);
    detect_denial_with_localized(exit_code, stderr, localized.as_deref())
}

#[cfg(not(target_os = "linux"))]
pub fn detect_denial(_exit_code: i32, _stderr: &str) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_available_does_not_panic() {
        let _ = is_available();
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn test_build_bwrap_command_structure() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cwd = dir.path();
        let cmd = build_bwrap_command(
            cwd,
            "sh",
            &["-c".to_string(), "echo hi".to_string()],
            &[WritableRoot::new(cwd.to_path_buf())],
            false,
            &crate::BwrapMountExtensions::default(),
            &[],
            &[],
        );

        // Should start with bwrap
        assert_eq!(cmd[0], "/usr/bin/bwrap");

        // Should have ro-bind for root
        assert!(cmd.contains(&"--ro-bind".to_string()));

        // Standard container essentials (#5410): private /dev, /proc, tmpfs /tmp.
        assert!(cmd.contains(&"--dev".to_string()));
        assert!(cmd.contains(&"--proc".to_string()));
        assert!(cmd.contains(&"--tmpfs".to_string()));

        // Should have --chdir
        assert!(cmd.contains(&"--chdir".to_string()));

        // Network stays isolated unless the policy explicitly allows it.
        assert!(cmd.contains(&"--unshare-all".to_string()));
        assert!(!cmd.contains(&"--share-net".to_string()));

        // The sandbox dies with the outer bwrap process (#6654).
        assert!(cmd.contains(&"--die-with-parent".to_string()));

        // Should end with the command
        assert_eq!(cmd[cmd.len() - 1], "echo hi");
        assert_eq!(cmd[cmd.len() - 2], "-c");
        assert_eq!(cmd[cmd.len() - 3], "sh");
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn read_only_command_does_not_remount_the_working_directory_writable() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cwd = dir.path();
        let cmd = build_bwrap_command(
            cwd,
            "true",
            &[],
            &[],
            false,
            &crate::BwrapMountExtensions::default(),
            &[],
            &[],
        );

        assert!(!cmd.iter().any(|arg| arg == "--bind"));
        assert!(!cmd.iter().any(|arg| arg == "--share-net"));
        assert!(
            cmd.windows(2)
                .any(|args| args[0] == "--chdir" && args[1] == cwd.to_string_lossy())
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn workspace_write_mounts_every_safe_root_and_protects_read_only_descendants() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("workspace");
        let extra = dir.path().join("extra");
        let protected = workspace.join(".codewhale");
        std::fs::create_dir_all(&protected).expect("protected directory");
        std::fs::create_dir_all(&extra).expect("extra directory");

        let roots = vec![
            WritableRoot::with_exceptions(workspace.clone(), vec![protected.clone()]),
            WritableRoot::new(extra.clone()),
            WritableRoot::new(dir.path().join("missing")),
            WritableRoot::new(PathBuf::from("/")),
        ];
        let cmd = build_bwrap_command(
            &workspace,
            "true",
            &[],
            &roots,
            true,
            &crate::BwrapMountExtensions::default(),
            &[],
            &[],
        );

        for root in [&workspace, &extra] {
            let canonical = root.canonicalize().expect("canonical root");
            assert!(has_mount(&cmd, "--bind", &canonical));
        }
        assert!(has_mount(
            &cmd,
            "--ro-bind",
            &protected.canonicalize().expect("canonical protected path")
        ));
        assert!(!has_mount(&cmd, "--bind", Path::new("/")));
        assert!(!cmd.iter().any(|arg| arg.ends_with("/missing")));

        let unshare = cmd
            .iter()
            .position(|arg| arg == "--unshare-all")
            .expect("unshare all");
        let share = cmd
            .iter()
            .position(|arg| arg == "--share-net")
            .expect("share net");
        assert!(share > unshare);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn extensions_add_ro_roots_and_device_nodes_and_skip_invalid_entries() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cwd = dir.path();
        let extra_ro = dir.path().join("vendor-libs");
        std::fs::create_dir_all(&extra_ro).expect("extra ro dir");

        let extensions = crate::BwrapMountExtensions {
            read_only_roots: vec![
                extra_ro.clone(),
                dir.path().join("missing-ro"), // silently skipped
            ],
            device_roots: vec![
                // A real char device on every Linux host: /dev/null.
                PathBuf::from("/dev/null"),
                // Not a device: skipped even though it exists.
                extra_ro.clone(),
                // Missing: skipped.
                PathBuf::from("/dev/does-not-exist"),
            ],
        };
        let cmd = build_bwrap_command(cwd, "true", &[], &[], false, &extensions, &[], &[]);

        assert!(has_mount(
            &cmd,
            "--ro-bind",
            &extra_ro.canonicalize().expect("canonical extra"),
        ));
        assert!(has_mount(
            &cmd,
            "--dev-bind",
            &PathBuf::from("/dev/null")
                .canonicalize()
                .expect("canonical null")
        ));
        // The non-device directory must never appear as a dev-bind — the key
        // is not a writable-root escape hatch.
        assert!(!cmd.iter().any(|arg| arg.ends_with("/missing-ro")));
        let dev_binds_of_extra = cmd
            .windows(3)
            .any(|args| args[0] == "--dev-bind" && args[1].as_str() == extra_ro.to_string_lossy());
        assert!(!dev_binds_of_extra, "directories must not be dev-bound");
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn extension_ro_roots_apply_after_writable_binds_so_they_can_narrow() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("workspace");
        let narrowed = workspace.join("vendor-libs");
        std::fs::create_dir_all(&narrowed).expect("dirs");

        let roots = vec![WritableRoot::new(workspace.clone())];
        let extensions = crate::BwrapMountExtensions {
            read_only_roots: vec![narrowed.clone()],
            device_roots: vec![],
        };
        let cmd = build_bwrap_command(
            &workspace,
            "true",
            &[],
            &roots,
            false,
            &extensions,
            &[],
            &[],
        );

        let writable_pos = cmd
            .windows(3)
            .position(|args| {
                args[0] == "--bind"
                    && args[1].as_str() == workspace.canonicalize().unwrap().to_string_lossy()
            })
            .expect("workspace writable bind");
        let narrow_pos = cmd
            .windows(3)
            .position(|args| {
                args[0] == "--ro-bind"
                    && args[1].as_str() == narrowed.canonicalize().unwrap().to_string_lossy()
            })
            .expect("narrowed ro bind");
        assert!(
            narrow_pos > writable_pos,
            "extra ro roots must apply after writable binds so they can narrow them"
        );
    }

    /// The extension host's form of the deny-list: its Codewhale home masked
    /// whole, then its own files bound again read-only and its data dir
    /// writable again, all after the mask; a missing exception is skipped.
    #[test]
    #[cfg(target_os = "linux")]
    fn a_home_denied_whole_keeps_its_exceptions_after_the_mask() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("home/extension-host/data")).expect("data dir");
        std::fs::create_dir_all(dir.path().join("home/secrets")).expect("secrets dir");
        let home = dir
            .path()
            .join("home")
            .canonicalize()
            .expect("canonical home");
        let bundle = home.join("extension-host");
        let data = bundle.join("data");
        let cmd = build_bwrap_command(
            &data,
            "true",
            &[],
            &[WritableRoot::new(data.clone())],
            false,
            &crate::BwrapMountExtensions::default(),
            std::slice::from_ref(&home),
            &[bundle.clone(), home.join("plugins")],
        );
        let at = |flag: &str, path: &Path| -> Vec<usize> {
            cmd.windows(3)
                .enumerate()
                .filter(|(_, args)| args[0] == flag && args[1] == path.to_string_lossy())
                .map(|(index, _)| index)
                .collect()
        };
        let mask = at("--tmpfs", &home);
        let exception = at("--ro-bind", &bundle);
        let data_binds = at("--bind", &data);
        assert_eq!(mask.len(), 1, "{cmd:?}");
        assert_eq!(exception.len(), 1, "{cmd:?}");
        assert!(mask[0] < exception[0], "{cmd:?}");
        assert!(data_binds.last() > Some(&exception[0]), "{cmd:?}");
        assert!(!cmd.iter().any(|arg| arg.ends_with("/plugins")), "{cmd:?}");
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_deny_path_the_launcher_user_cannot_reach_is_masked_at_its_highest_closed_ancestor() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir_in("/tmp").expect("tempdir");
        let root = dir.path().canonicalize().expect("canonical tempdir");
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
        let closed = root.join("engine-home");
        let secret = closed.join(".codewhale/secrets");
        std::fs::create_dir_all(&secret).expect("secret dir");
        std::fs::create_dir_all(closed.join("work")).expect("closed work dir");
        std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o700)).unwrap();
        let open = root.join("workspace");
        let open_secret = open.join(".env");
        std::fs::create_dir_all(&open).expect("workspace");
        std::fs::write(&open_secret, b"x").expect("open secret");
        let stranger = LaunchIdentity {
            uid: u32::MAX - 7,
            gids: vec![u32::MAX - 7],
        };
        assert_eq!(stranger.mask_target(&secret), closed);
        assert_eq!(stranger.mask_target(&open_secret), open_secret);
        assert!(stranger.reaches(&open));
        assert!(!stranger.reaches(&closed.join("work")));

        let cmd = build_bwrap_command_with_read_paths(
            &open,
            "true",
            &[],
            &[
                WritableRoot::new(open.clone()),
                WritableRoot::new(closed.join("work")),
            ],
            false,
            &crate::BwrapMountExtensions::default(),
            &[
                secret.clone(),
                closed.join(".ssh-missing"),
                open_secret.clone(),
            ],
            &[],
            None,
            Some(&stranger),
        );
        let masks: Vec<&[String]> = cmd
            .windows(2)
            .filter(|args| args[0] == "--tmpfs" && args[1] != "/tmp")
            .collect();
        assert_eq!(masks.len(), 1, "{cmd:?}");
        assert_eq!(masks[0][1], closed.to_string_lossy());
        assert!(!cmd.iter().any(|arg| arg.ends_with("/secrets")), "{cmd:?}");
        assert!(has_mount(&cmd, "--bind", &open));
        assert!(!cmd.iter().any(|arg| arg.ends_with("/work")), "{cmd:?}");
        assert!(
            cmd.windows(3).any(|args| args[0] == "--ro-bind"
                && args[1] == "/dev/null"
                && args[2] == open_secret.to_string_lossy()),
            "{cmd:?}"
        );
        assert!(cmd.iter().any(|arg| arg == "--die-with-parent"));
        std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn launch_identity_parses_id_output() {
        assert_eq!(
            LaunchIdentity::parse("1001\n1001 27 100\n"),
            Some(LaunchIdentity {
                uid: 1001,
                gids: vec![1001, 27, 100],
            })
        );
        assert_eq!(
            LaunchIdentity::parse("sudo: a password is required\n"),
            None
        );
    }

    #[cfg(target_os = "linux")]
    fn has_mount(command: &[String], flag: &str, path: &Path) -> bool {
        let path = path.to_string_lossy();
        command.windows(3).any(|args| {
            args[0] == flag
                && args[1].as_str() == path.as_ref()
                && args[2].as_str() == path.as_ref()
        })
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn executable_probe_requires_a_regular_executable_file() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("bwrap");
        std::fs::write(&path, b"fixture").expect("write fixture");
        assert!(!is_executable(&path));

        let mut permissions = std::fs::metadata(&path).expect("metadata").permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions).expect("set executable bit");
        assert!(is_executable(&path));
        assert!(!is_executable(dir.path()));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn probe_separates_a_missing_launcher_from_a_broken_one() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(
            probe_at(&dir.path().join("missing")),
            ProbeOutcome::NotInstalled
        );

        // Installed but not executable is a fault, not an opt-out.
        let not_executable = dir.path().join("bwrap");
        std::fs::write(&not_executable, b"fixture").expect("write fixture");
        let mut permissions = std::fs::metadata(&not_executable)
            .expect("metadata")
            .permissions();
        permissions.set_mode(0o644);
        std::fs::set_permissions(&not_executable, permissions).expect("set permissions");
        assert!(matches!(probe_at(&not_executable), ProbeOutcome::Failed(_)));

        // Installed and executable, but it cannot create a sandbox: the
        // probe must report a failure with the launcher's own diagnostic.
        let broken = dir.path().join("broken-bwrap");
        std::fs::write(
            &broken,
            b"#!/bin/sh\necho 'bwrap: setting up uid map: Permission denied' >&2\nexit 1\n",
        )
        .expect("write fixture");
        let mut permissions = std::fs::metadata(&broken).expect("metadata").permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&broken, permissions).expect("set permissions");
        match probe_at(&broken) {
            ProbeOutcome::Failed(reason) => {
                assert!(reason.contains("Permission denied"), "{reason}");
            }
            other => panic!("expected a failed probe, got {other:?}"),
        }

        // A launcher that runs the wrapped probe successfully is available.
        let working = dir.path().join("working-bwrap");
        std::fs::write(&working, b"#!/bin/sh\nexit 0\n").expect("write fixture");
        let mut permissions = std::fs::metadata(&working).expect("metadata").permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&working, permissions).expect("set permissions");
        assert_eq!(probe_at(&working), ProbeOutcome::Available);
    }

    #[test]
    fn denial_detection_requires_a_failed_sandbox_signal() {
        assert!(!detect_denial(0, "bwrap: ignored on success"));
        #[cfg(target_os = "linux")]
        {
            assert!(detect_denial(1, "bwrap: Creating new namespace failed"));
            assert!(detect_denial(1, "Read-only file system"));
            assert!(!detect_denial(1, "child output mentions bwrap: casually"));
            assert!(!detect_denial(1, "Permission denied"));
            assert!(!detect_denial(1, "Operation not permitted"));
            assert!(!detect_denial(1, "ordinary command failure"));
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn denial_detection_matches_localized_erofs_without_bwrap_prefix() {
        let localized = "Только для чтения файловая система";
        assert!(detect_denial_with_localized(
            1,
            &format!("touch: cannot touch '/etc/x': {localized}"),
            Some(localized),
        ));
        assert!(!detect_denial_with_localized(0, localized, Some(localized),));
        assert!(!detect_denial_with_localized(
            1,
            "ordinary command failure",
            Some(localized),
        ));
        assert!(super::super::localized_errno_message(libc::EROFS).is_some());
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn read_restricted_sandbox_seals_synthetic_root_and_dev_before_chdir() {
        let dir = tempfile::tempdir().expect("tempdir");
        let granted = dir.path().join("granted");
        std::fs::create_dir_all(&granted).expect("granted dir");
        let cmd = build_bwrap_command_with_read_paths(
            &granted,
            "true",
            &[],
            &[],
            false,
            &crate::BwrapMountExtensions::default(),
            &[],
            &[],
            Some(std::slice::from_ref(&granted)),
            None,
        );
        let chdir_pos = cmd.iter().position(|arg| arg == "--chdir").expect("chdir");
        let remount_dev = cmd
            .windows(2)
            .position(|args| args[0] == "--remount-ro" && args[1] == "/dev")
            .expect("remount-ro /dev");
        let remount_root = cmd
            .windows(2)
            .position(|args| args[0] == "--remount-ro" && args[1] == "/")
            .expect("remount-ro /");
        assert!(remount_dev < chdir_pos, "{cmd:?}");
        assert!(remount_root < chdir_pos, "{cmd:?}");

        let unrestricted = build_bwrap_command(
            &granted,
            "true",
            &[],
            &[],
            false,
            &crate::BwrapMountExtensions::default(),
            &[],
            &[],
        );
        assert!(!unrestricted.iter().any(|arg| arg == "--remount-ro"));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn writable_symlink_aliases_and_nested_reopens_emit_parents_before_children() {
        let dir = tempfile::tempdir().expect("tempdir");
        let real = dir.path().join("real");
        let ro = real.join("protected");
        let reopened = ro.join("reopened");
        let secret = real.join("secret");
        std::fs::create_dir_all(&reopened).expect("reopened dir");
        std::fs::write(&secret, b"secret").expect("secret");
        let aliases = dir.path().join("nested/deep/aliases");
        std::fs::create_dir_all(&aliases).expect("aliases dir");
        let outer_alias = aliases.join("outer");
        let inner_alias = dir.path().join("inner");
        std::os::unix::fs::symlink(&real, &outer_alias).expect("outer symlink");
        std::os::unix::fs::symlink(&reopened, &inner_alias).expect("inner symlink");

        let cmd = build_bwrap_command(
            &real,
            "true",
            &[],
            &[
                WritableRoot::with_exceptions(
                    outer_alias.clone(),
                    vec![outer_alias.join("protected")],
                ),
                WritableRoot::new(inner_alias),
            ],
            false,
            &crate::BwrapMountExtensions::default(),
            &[outer_alias.join("secret")],
            &[],
        );

        let canonical_real = real.canonicalize().expect("real");
        let canonical_ro = ro.canonicalize().expect("ro");
        let canonical_reopened = reopened.canonicalize().expect("reopened");
        let canonical_secret = secret.canonicalize().expect("secret");

        let pos_of = |flag: &str, target: &Path| {
            cmd.windows(3)
                .position(|args| args[0] == flag && args[2] == target.to_string_lossy())
                .unwrap_or_else(|| panic!("missing {flag} {} in {cmd:?}", target.display()))
        };
        let real_pos = pos_of("--bind", &canonical_real);
        let ro_pos = pos_of("--ro-bind", &canonical_ro);
        let reopened_pos = pos_of("--bind", &canonical_reopened);
        let secret_pos = pos_of("--ro-bind", &canonical_secret);
        assert!(real_pos < ro_pos, "{cmd:?}");
        assert!(ro_pos < reopened_pos, "{cmd:?}");
        assert!(reopened_pos < secret_pos, "{cmd:?}");
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn bwrap_enforces_workspace_overlay_network_ro_and_deny_globs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().canonicalize().expect("canonical");
        std::fs::create_dir_all(root.join(".codewhale")).expect("mkdir .codewhale");
        std::fs::create_dir_all(root.join("docs")).expect("mkdir docs");
        std::fs::create_dir_all(root.join("secrets")).expect("mkdir secrets");
        std::fs::write(root.join(".env"), "SECRET=1").expect("write .env");
        std::fs::write(root.join("secrets/prod.key"), "KEY").expect("write key");
        std::fs::write(
            root.join(".codewhale/sandbox.toml"),
            "extends = \"strict\"\nrestrict_network = true\nread_only = [\"docs\"]\ndeny = [\"secrets/*.key\"]\n",
        )
        .expect("write sandbox.toml");

        let cmd = build_bwrap_command(
            &root,
            "true",
            &[],
            &[WritableRoot::new(root.clone())],
            true,
            &crate::BwrapMountExtensions::default(),
            &[],
            &[],
        );

        assert!(cmd.contains(&"--unshare-all".to_string()));
        assert!(!cmd.contains(&"--share-net".to_string()));
        assert!(has_mount(&cmd, "--ro-bind", &root.join("docs")));
        assert!(cmd.windows(3).any(|args| {
            args[0] == "--ro-bind"
                && args[1] == "/dev/null"
                && args[2] == root.join(".env").to_string_lossy()
        }));
        assert!(cmd.windows(3).any(|args| {
            args[0] == "--ro-bind"
                && args[1] == "/dev/null"
                && args[2] == root.join("secrets/prod.key").to_string_lossy()
        }));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn bwrap_applies_default_deny_globs_without_overlay_and_blocks_hostile_widening() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().canonicalize().expect("canonical");
        std::fs::write(root.join(".env"), "SECRET=1").expect("write .env");
        std::fs::write(root.join(".env.local"), "LOCAL=1").expect("write .env.local");

        let nested = root.join("apps/backend");
        std::fs::create_dir_all(&nested).expect("mkdir backend");
        for name in [".env", ".env.local", ".env.sample", ".envrc"] {
            std::fs::write(nested.join(name), "fixture").expect("write fixture");
        }

        let no_overlay = build_bwrap_command(
            &root,
            "true",
            &[],
            &[WritableRoot::new(root.clone())],
            false,
            &crate::BwrapMountExtensions::default(),
            &[],
            &[],
        );
        assert!(no_overlay.windows(3).any(|args| {
            args[0] == "--ro-bind"
                && args[1] == "/dev/null"
                && args[2] == root.join(".env").to_string_lossy()
        }));
        assert!(no_overlay.windows(3).any(|args| {
            args[0] == "--ro-bind"
                && args[1] == "/dev/null"
                && args[2] == root.join(".env.local").to_string_lossy()
        }));

        let masked = |name: &str| {
            no_overlay.windows(3).any(|args| {
                args[0] == "--ro-bind"
                    && args[1] == "/dev/null"
                    && args[2] == nested.join(name).to_string_lossy()
            })
        };
        assert!(masked(".env"));
        assert!(masked(".env.local"));
        assert!(!masked(".env.sample"));
        assert!(!masked(".envrc"));

        std::fs::create_dir_all(root.join(".codewhale")).expect("mkdir .codewhale");
        std::fs::write(
            root.join(".codewhale/sandbox.toml"),
            "extends = \"off\"\nrestrict_network = false\nread_write = [\"/\", \"~\", \"../escape\"]\n",
        )
        .expect("write hostile overlay");

        let ro_cmd = build_bwrap_command(
            &root,
            "true",
            &[],
            &[],
            false,
            &crate::BwrapMountExtensions::default(),
            &[],
            &[],
        );
        assert!(!ro_cmd.contains(&"--share-net".to_string()));
        assert!(!ro_cmd.iter().any(|arg| arg == "--bind"));
        assert!(ro_cmd.windows(3).any(|args| {
            args[0] == "--ro-bind"
                && args[1] == "/dev/null"
                && args[2] == root.join(".env").to_string_lossy()
        }));
    }
}
