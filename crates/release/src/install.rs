//! How *this* binary was installed, and therefore which command updates it.
//!
//! `codewhale update` replaces the running executable in place. That is the
//! right thing for a binary the user downloaded from GitHub Releases, and the
//! wrong thing for one a package manager owns: overwriting Homebrew's Cellar
//! binary or npm's `node_modules` payload leaves the manager's metadata
//! describing a version that is no longer on disk, and the next
//! `brew upgrade` / `npm install -g` silently reverts the user.
//!
//! So before we tell anyone to run anything, we work out who owns the file.
//! Detection is path-based where managers use distinct prefixes. Omarchy's
//! AUR packages live in the ordinary `/usr/bin` prefix, so that case also
//! consults the local pacman ownership database. No network access is needed.
//!
//! This is the one ownership check: `codewhale update`, `doctor`, `uninstall`,
//! rollback and automatic updates all ask [`InstallMethod::detect`]. Do not add
//! a second path list beside it.

use std::path::{Path, PathBuf};
#[cfg(target_os = "linux")]
use std::process::{Command, Stdio};

/// Environment variable that overrides install-method detection.
///
/// Accepts `npm`, `homebrew` (or `brew`), `cargo`, `omarchy`, `scoop`,
/// `winget`, `nightly`, and `binary`.
/// Anything else is ignored and detection falls back to automatic detection.
/// Packagers who relocate the binary somewhere the heuristics cannot read —
/// and users debugging a wrong guess — set this. Recognized managed paths
/// take precedence; `binary` cannot authorize overwriting a package-owned file.
pub const INSTALL_METHOD_ENV: &str = "CODEWHALE_INSTALL_METHOD";

/// Shared migration instructions for every runtime update surface. The new
/// directory avoids guessing ownership or overwriting a mixed installation.
pub const GITHUB_MIGRATION_HELP: &str = r#"Install the official GitHub release into a fresh user directory (macOS/Linux):
  mkdir -p "$HOME/.local"
  codewhale_install_dir="$(mktemp -d "$HOME/.local/codewhale-release.XXXXXX")"
  curl -fsSL https://codewhale.net/install.sh | CODEWHALE_INSTALL_DIR="$codewhale_install_dir" sh
  "$codewhale_install_dir/codewhale" --version
  export PATH="$codewhale_install_dir:$PATH"
  hash -r
  command -v codewhale codew
Future updates: "$codewhale_install_dir/codewhale" update
Keep the chosen PATH directory in your shell profile after verifying it.
Windows: https://github.com/codewhale-hq/Codewhale/releases/latest
PATH and migration: https://github.com/codewhale-hq/Codewhale/blob/main/docs/INSTALL.md"#;

pub const DESKTOP_APP_UPDATE: &str = "Codewhale > Check for Updates";

pub const DESKTOP_APP_UPDATE_HELP: &str = "The Codewhale app updates this copy together with the app. Use Codewhale > Check for Updates. `codewhale update` never writes inside the app.";

/// The package manager (if any) that owns the running executable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InstallMethod {
    /// Global npm install — the `codewhale` package under `node_modules`.
    Npm,
    /// Homebrew — a binary under a `Cellar` or `linuxbrew` prefix.
    Homebrew,
    /// `cargo install` — a binary under `~/.cargo/bin`.
    Cargo,
    /// An AUR/pacman package installed on Omarchy.
    Omarchy,
    /// Scoop — a binary under a `scoop/apps` prefix.
    Scoop,
    /// A WinGet portable package under `Microsoft/WinGet/Packages`.
    WinGet,
    DesktopApp,
    /// A system or distribution directory (`/usr/bin`, the Nix and Guix
    /// stores, Windows system folders, Chocolatey) whose owning package
    /// manager is not known.
    System,
    /// The Windows setup installer: `<root>\bin\codewhale.exe` beside its
    /// `Uninstall.exe`. `codewhale update` replaces the binary in place; the
    /// installer removes it.
    WindowsInstaller,
    /// A self-updating layout in a folder this account cannot write.
    ReadOnly,
    Nightly,
    /// A release binary the user placed on disk themselves. The default.
    Binary,
}

impl InstallMethod {
    /// Detect from an executable path, honouring [`INSTALL_METHOD_ENV`].
    ///
    /// `std::env::current_exe()` follows symlinks on Linux but not on macOS,
    /// where a Homebrew launch reports `/opt/homebrew/bin/codewhale` instead
    /// of the `Cellar` file it points at. When the path as given looks
    /// self-updatable, the symlink target is checked too, and a package
    /// manager that owns the real file wins.
    #[must_use]
    pub fn detect(exe: &Path) -> Self {
        let detected = Self::owner(exe);
        // An override can identify a relocated package, but cannot authorize
        // replacing a file that a known package manager owns. An unknown
        // system directory may be named by it, but only as another manager.
        match std::env::var(INSTALL_METHOD_ENV)
            .ok()
            .and_then(|raw| Self::from_token(&raw))
        {
            Some(forced)
                if detected.supports_self_update()
                    || (detected == Self::System && !forced.supports_self_update()) =>
            {
                forced
            }
            _ => detected,
        }
        .for_build(option_env!("CODEWHALE_NIGHTLY_VERSION"))
        .unless_unwritable(exe)
    }

    fn for_build(self, nightly_version: Option<&str>) -> Self {
        if nightly_version.is_some() && self.supports_self_update() {
            Self::Nightly
        } else {
            self
        }
    }

    /// A copy that would update itself, but whose folder this account cannot
    /// write, cannot apply an update: say so before offering or staging one.
    fn unless_unwritable(self, exe: &Path) -> Self {
        let Some(dir) = exe.parent().filter(|dir| dir.is_dir()) else {
            return self;
        };
        if self.supports_self_update()
            && tempfile::Builder::new()
                .prefix(".codewhale-write-probe")
                .tempfile_in(dir)
                .is_err()
        {
            return Self::ReadOnly;
        }
        self
    }

    /// Who owns `exe` on disk, ignoring [`INSTALL_METHOD_ENV`]: the answer for
    /// a file that is not the running executable.
    #[must_use]
    pub fn owner(exe: &Path) -> Self {
        let mut detected = Self::detect_with_omarchy_probe(exe, omarchy_package_owns);
        if detected.supports_self_update()
            && let Ok(real) = std::fs::canonicalize(exe)
            && real != exe
        {
            let owner = Self::detect_with_omarchy_probe(&real, omarchy_package_owns);
            if !owner.supports_self_update() {
                detected = owner;
            }
        }
        detected
    }

    fn detect_with_omarchy_probe(exe: &Path, owns_package: impl FnOnce(&Path) -> bool) -> Self {
        let mut path_method = Self::from_path(exe);
        let unlisted = path_method == Self::Cargo
            && exe
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| crate::installs::cargo_record_lists(exe, name) == Some(false));
        if unlisted {
            path_method = Self::Binary;
        }
        match path_method {
            Self::Binary if windows_installer_uninstaller(exe).is_some() => {
                return Self::WindowsInstaller;
            }
            Self::Binary if !unlisted && crate::installs::cargo_owns_a_command_beside(exe) => {
                return Self::Cargo;
            }
            Self::Binary | Self::System => {}
            _ => return path_method,
        }
        if owns_package(exe) {
            Self::Omarchy
        } else {
            path_method
        }
    }

    /// Path-only detection, with no environment lookup. Split out from
    /// [`detect`](Self::detect) so tests can exercise the heuristics without
    /// mutating process-global state.
    #[must_use]
    pub fn from_path(exe: &Path) -> Self {
        let components: Vec<String> = exe
            .components()
            .filter_map(|c| c.as_os_str().to_str())
            .map(str::to_ascii_lowercase)
            .collect();

        let has = |name: &str| components.iter().any(|c| c == name);

        if components.windows(3).any(|parts| {
            parts[0].ends_with(".app") && parts[1] == "contents" && parts[2] == "macos"
        }) || components
            .windows(2)
            .any(|pair| pair[0] == "gpui" && pair[1] == "engine")
        {
            return Self::DesktopApp;
        }

        if has(".codewhale-nightly") {
            return Self::Nightly;
        }

        // npm is checked first: a `node_modules` install *inside* a Homebrew
        // or Termux prefix is still npm's to update.
        if has("node_modules") {
            return Self::Npm;
        }
        if has("cellar") || has(".linuxbrew") || has("linuxbrew") {
            return Self::Homebrew;
        }
        let pair = |first: &str, second: &str| {
            components
                .windows(2)
                .any(|pair| pair[0] == first && pair[1] == second)
        };
        if pair("scoop", "apps") {
            return Self::Scoop;
        }
        if pair("winget", "packages") || pair("winget", "links") {
            return Self::WinGet;
        }
        // `.cargo/bin/codewhale` — require the pair so an unrelated `bin`
        // directory does not read as a Cargo install.
        if components
            .windows(2)
            .any(|pair| pair[0] == ".cargo" && pair[1] == "bin")
        {
            return Self::Cargo;
        }
        let system_prefix = [
            "/usr/bin",
            "/usr/sbin",
            "/bin",
            "/sbin",
            "/nix/store",
            "/gnu/store",
        ]
        .iter()
        .any(|prefix| exe.starts_with(prefix));
        if system_prefix
            || has("windows")
            || has("windowsapps")
            || has("scoop")
            || has("chocolatey")
        {
            return Self::System;
        }
        Self::Binary
    }

    fn from_token(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "npm" => Some(Self::Npm),
            "homebrew" | "brew" => Some(Self::Homebrew),
            "cargo" => Some(Self::Cargo),
            "omarchy" => Some(Self::Omarchy),
            "scoop" => Some(Self::Scoop),
            "winget" => Some(Self::WinGet),
            "desktop" | "app" => Some(Self::DesktopApp),
            "system" => Some(Self::System),
            "nightly" => Some(Self::Nightly),
            "binary" | "release" => Some(Self::Binary),
            _ => None,
        }
    }

    /// The exact shell command that updates this install.
    ///
    /// Homebrew's primary formula is `codewhale`. Existing Cellar paths
    /// under the legacy `deepseek-tui` name still detect as Homebrew; those
    /// installs can keep using `brew upgrade deepseek-tui` during the
    /// overlap window, but new notices name the Codewhale formula.
    #[must_use]
    pub fn update_command(self) -> &'static str {
        match self {
            Self::Npm => "npm install -g codewhale@latest",
            Self::Homebrew => "brew upgrade codewhale",
            Self::Cargo => "cargo install codewhale-cli --locked --force",
            Self::Omarchy => "omarchy update",
            Self::Scoop => "scoop update codewhale",
            Self::WinGet => "winget upgrade --id HunterBown.CodeWhale",
            Self::DesktopApp => DESKTOP_APP_UPDATE,
            Self::System => "the package manager that installed it",
            Self::ReadOnly => "the installer, into a folder you own",
            Self::Nightly => "codewhale-nightly update",
            Self::WindowsInstaller | Self::Binary => "codewhale update",
        }
    }

    #[must_use]
    pub fn uninstall_command(self) -> &'static str {
        match self {
            Self::Npm => "npm uninstall -g codewhale",
            Self::Homebrew => {
                "brew uninstall codewhale (use the owning formula name for a legacy formula)"
            }
            Self::Cargo => "cargo uninstall codewhale-cli --root <the owning Cargo install root>",
            Self::Omarchy => {
                "pacman -Qo <the executable path>, then remove that package with your package manager"
            }
            Self::Scoop => "scoop uninstall codewhale",
            Self::WinGet => "winget uninstall --id HunterBown.CodeWhale",
            Self::DesktopApp => "remove the Codewhale app; this Engine is part of it",
            Self::System => "remove it with the package manager that installed it",
            Self::ReadOnly => "remove it as the account that owns its folder",
            Self::Nightly => "codewhale-nightly uninstall",
            Self::WindowsInstaller => "Settings > Apps > CodeWhale > Uninstall",
            Self::Binary => "codewhale uninstall --yes",
        }
    }

    /// Whether `codewhale update` may replace this binary in place.
    ///
    /// False for every package-managed install: see the module docs for why
    /// overwriting a managed binary is worse than doing nothing.
    #[must_use]
    pub fn supports_self_update(self) -> bool {
        matches!(self, Self::Binary | Self::WindowsInstaller)
    }

    /// Short human label, for messages that name the owner of the install.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Npm => "npm",
            Self::Homebrew => "Homebrew",
            Self::Cargo => "Cargo",
            Self::Omarchy => "Omarchy",
            Self::Scoop => "Scoop",
            Self::WinGet => "WinGet",
            Self::DesktopApp => "the Codewhale app",
            Self::System => "a system package manager",
            Self::ReadOnly => "a folder this account cannot write",
            Self::Nightly => "the nightly channel",
            Self::WindowsInstaller => "the Codewhale Windows installer",
            Self::Binary => "release binary",
        }
    }
}

/// `<root>\Uninstall.exe` when `exe` is `<root>\bin\<name>` from the Windows
/// setup installer, identified by the files only that installer writes.
pub(crate) fn windows_installer_uninstaller(exe: &Path) -> Option<PathBuf> {
    let bin = exe.parent()?;
    if !bin
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("bin"))
    {
        return None;
    }
    let root = bin.parent()?;
    let uninstaller = root.join("Uninstall.exe");
    [&uninstaller, &root.join("update-user-path.ps1")]
        .iter()
        .all(|path| std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file()))
        .then_some(uninstaller)
}

#[cfg(target_os = "linux")]
fn omarchy_package_owns(exe: &Path) -> bool {
    if !Path::new("/usr/share/omarchy/version").is_file() {
        return false;
    }

    Command::new("pacman")
        .args(["-Qo"])
        .arg(exe)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(not(target_os = "linux"))]
fn omarchy_package_owns(_exe: &Path) -> bool {
    false
}

/// Detect the install method for the currently running executable.
///
/// Returns [`InstallMethod::Binary`] when the executable path cannot be
/// resolved — the conservative answer, because it is the one that tells the
/// user to run our own updater rather than a package manager command that may
/// not apply to them.
#[must_use]
pub fn current_install_method() -> InstallMethod {
    match std::env::current_exe() {
        Ok(exe) => InstallMethod::detect(&exe),
        Err(_) => InstallMethod::Binary,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn npm_global_install_is_detected_from_node_modules() {
        let exe = PathBuf::from("/usr/local/lib/node_modules/codewhale/bin/codewhale");
        assert_eq!(InstallMethod::from_path(&exe), InstallMethod::Npm);
        assert_eq!(
            InstallMethod::Npm.update_command(),
            "npm install -g codewhale@latest"
        );
        assert!(!InstallMethod::Npm.supports_self_update());
    }

    #[test]
    fn homebrew_install_is_detected_from_cellar_on_both_prefixes() {
        for exe in [
            "/opt/homebrew/Cellar/codewhale/0.9.8/bin/codewhale",
            "/usr/local/Cellar/codewhale/0.9.8/bin/codewhale",
            "/home/linuxbrew/.linuxbrew/Cellar/codewhale/0.9.8/bin/codewhale",
            "/opt/homebrew/Cellar/deepseek-tui/0.9.4/bin/codewhale",
            "/usr/local/Cellar/deepseek-tui/0.9.4/bin/codewhale",
            "/home/linuxbrew/.linuxbrew/Cellar/deepseek-tui/0.9.4/bin/codewhale",
        ] {
            assert_eq!(
                InstallMethod::from_path(&PathBuf::from(exe)),
                InstallMethod::Homebrew,
                "{exe} should read as Homebrew"
            );
        }
        assert_eq!(
            InstallMethod::Homebrew.update_command(),
            "brew upgrade codewhale"
        );
        assert!(!InstallMethod::Homebrew.supports_self_update());
    }

    /// macOS reports the launcher symlink from `current_exe()`, so detection
    /// must follow it into `Cellar` before allowing an in-place update.
    #[cfg(unix)]
    #[test]
    fn homebrew_symlink_launcher_is_detected_through_its_target() {
        let root = tempfile::tempdir().unwrap();
        let cellar_bin = root.path().join("Cellar/codewhale/0.10.0/bin");
        std::fs::create_dir_all(&cellar_bin).unwrap();
        let real = cellar_bin.join("codewhale");
        std::fs::write(&real, b"binary").unwrap();
        let bin = root.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let launcher = bin.join("codewhale");
        std::os::unix::fs::symlink(&real, &launcher).unwrap();

        assert_eq!(InstallMethod::from_path(&launcher), InstallMethod::Binary);
        assert_eq!(InstallMethod::detect(&launcher), InstallMethod::Homebrew);

        // A plain release binary with no package owner stays self-updatable.
        let plain = bin.join("codew");
        std::fs::write(&plain, b"binary").unwrap();
        assert!(InstallMethod::detect(&plain).supports_self_update());
    }

    #[test]
    fn the_stable_updater_never_owns_a_nightly_build() {
        let nightly = "/home/u/.codewhale-nightly/versions/0.10.7-nightly.20270101/codewhale";
        assert_eq!(
            InstallMethod::from_path(Path::new(nightly)),
            InstallMethod::Nightly
        );
        assert!(!InstallMethod::Nightly.supports_self_update());
        assert!(
            crate::installs::update_answer(InstallMethod::Nightly, Path::new(nightly))
                .contains("`codewhale-nightly update`")
        );
        let stamped = Some("0.10.7-nightly.20270101");
        assert_eq!(
            InstallMethod::Binary.for_build(stamped),
            InstallMethod::Nightly
        );
        assert_eq!(
            InstallMethod::Homebrew.for_build(stamped),
            InstallMethod::Homebrew
        );
        assert_eq!(InstallMethod::Binary.for_build(None), InstallMethod::Binary);
    }

    #[test]
    fn cargo_install_requires_the_cargo_bin_pair() {
        assert_eq!(
            InstallMethod::from_path(&PathBuf::from("/home/u/.cargo/bin/codewhale")),
            InstallMethod::Cargo
        );
        // A bare `bin` directory is not a Cargo install.
        assert_eq!(
            InstallMethod::from_path(&PathBuf::from("/home/u/bin/codewhale")),
            InstallMethod::Binary
        );
        assert!(!InstallMethod::Cargo.supports_self_update());
        let root = tempfile::tempdir().unwrap();
        let bin = root.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        std::fs::write(
            root.path().join(".crates.toml"),
            b"[v1]\n\"other 0.1.0 (path+file:///src/other)\" = [\"other-bin\"]\n",
        )
        .unwrap();
        assert_eq!(
            InstallMethod::detect(&bin.join("codewhale")),
            InstallMethod::Binary
        );
        let record = format!(
            r#"{{"installs":{{"codewhale-cli 0.10.3":{{"bins":["{}"]}}}}}}"#,
            crate::installs::RECEIPT_COMMANDS[0]
        );
        std::fs::write(root.path().join(".crates2.json"), record).unwrap();
        for command in ["codewhale", "codew"] {
            assert_eq!(
                InstallMethod::detect(&bin.join(command)),
                InstallMethod::Cargo,
                "{command}"
            );
        }
        std::fs::remove_file(root.path().join(".crates2.json")).unwrap();
        std::fs::remove_file(root.path().join(".crates.toml")).unwrap();
        std::fs::create_dir(root.path().join(".crates.toml")).unwrap();
        assert_eq!(
            InstallMethod::detect(&bin.join("codewhale")),
            InstallMethod::Cargo
        );
    }

    #[test]
    fn npm_wins_over_an_enclosing_manager_prefix() {
        // npm installed under a Homebrew-managed node prefix is still npm's.
        let exe = PathBuf::from("/opt/homebrew/lib/node_modules/codewhale/bin/codewhale");
        assert_eq!(InstallMethod::from_path(&exe), InstallMethod::Npm);
    }

    #[test]
    fn system_directories_are_owned_but_user_release_paths_self_update() {
        for path in [
            "/usr/bin/codewhale",
            "/usr/sbin/codewhale",
            "/bin/codewhale",
            "/nix/store/pkg/bin/codewhale",
            "/gnu/store/pkg/bin/codewhale",
            "/Users/u/scoop/shims/codewhale.exe",
            "/Windows/System32/codewhale.exe",
        ] {
            assert_eq!(
                InstallMethod::from_path(Path::new(path)),
                InstallMethod::System,
                "{path}"
            );
        }
        for path in [
            "/usr/local/bin/codewhale",
            "/home/u/.local/bin/codewhale",
            "/data/data/com.termux/files/usr/bin/codewhale",
        ] {
            assert_eq!(
                InstallMethod::from_path(Path::new(path)),
                InstallMethod::Binary,
                "{path}"
            );
        }
    }

    #[test]
    fn omarchy_probe_only_claims_package_owned_plain_paths() {
        let managed = PathBuf::from("/usr/bin/codewhale");
        assert_eq!(
            InstallMethod::detect_with_omarchy_probe(&managed, |_| true),
            InstallMethod::Omarchy
        );
        assert_eq!(
            InstallMethod::detect_with_omarchy_probe(&managed, |_| false),
            InstallMethod::System
        );

        let npm = PathBuf::from("/usr/lib/node_modules/codewhale/bin/codewhale");
        assert_eq!(
            InstallMethod::detect_with_omarchy_probe(&npm, |_| {
                panic!("a path-owned install must not query pacman")
            }),
            InstallMethod::Npm
        );
    }

    #[test]
    fn termux_and_plain_release_binaries_self_update() {
        for exe in [
            "/data/data/com.termux/files/usr/bin/codewhale",
            "/usr/local/bin/codewhale",
            "/home/u/Downloads/codewhale",
        ] {
            let method = InstallMethod::from_path(&PathBuf::from(exe));
            assert_eq!(method, InstallMethod::Binary, "{exe} should self-update");
            assert!(method.supports_self_update());
            assert_eq!(method.update_command(), "codewhale update");
        }
    }

    #[test]
    fn env_tokens_map_to_methods_and_junk_is_ignored() {
        assert_eq!(InstallMethod::from_token("npm"), Some(InstallMethod::Npm));
        assert_eq!(
            InstallMethod::from_token("  BREW "),
            Some(InstallMethod::Homebrew)
        );
        assert_eq!(
            InstallMethod::from_token("homebrew"),
            Some(InstallMethod::Homebrew)
        );
        assert_eq!(
            InstallMethod::from_token("cargo"),
            Some(InstallMethod::Cargo)
        );
        assert_eq!(
            InstallMethod::from_token("omarchy"),
            Some(InstallMethod::Omarchy)
        );
        assert_eq!(
            InstallMethod::from_token("binary"),
            Some(InstallMethod::Binary)
        );
        assert_eq!(InstallMethod::from_token("apt"), None);
    }

    #[test]
    fn omarchy_install_is_package_managed() {
        assert_eq!(InstallMethod::Omarchy.update_command(), "omarchy update");
        assert_eq!(InstallMethod::Omarchy.label(), "Omarchy");
        assert!(!InstallMethod::Omarchy.supports_self_update());
    }
}
