use crate::git_work_tree::{
    Layout, Setting, checked_repository, ensure_links_stay, path_from, says_gone, within,
};
use crate::{Git, run_bounded_git_with_timeout};
use anyhow::{Context, bail};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

const KNOWN_PROTOCOLS: [(&str, &str); 5] = [
    ("file", "user"),
    ("git", "always"),
    ("http", "always"),
    ("https", "always"),
    ("ssh", "always"),
];

/// What a fetch does with a setting that the repository brings.
#[derive(Debug, PartialEq, Eq)]
enum Rule {
    Keep,
    /// Use the person's own value, or this one if they have none.
    Reset(&'static str),
    Refuse,
}

/// The settings to put on top of the repository's own for a fetch from
/// `remote`, after checking the repository and where the remote leads.
pub(crate) fn checked_overrides(
    workspace: &Path,
    folder: &Path,
    remote: &str,
) -> anyhow::Result<Vec<(String, OsString)>> {
    let (layout, settings) = checked_repository(folder, ".")?;
    let Some(layout) = layout else {
        bail!("There is no Git repository in {}", folder.display());
    };
    let mut overrides = overrides(&settings)?;
    let is_local = leads_to_local_files(workspace, folder, remote, &layout, &settings)?;
    allow_known_protocols(&settings, is_local, &mut overrides)?;
    Ok(overrides.into_iter().collect())
}

fn allow_known_protocols(
    settings: &[Setting],
    is_local: bool,
    overrides: &mut BTreeMap<String, OsString>,
) -> anyhow::Result<()> {
    let own = |key: &str| {
        settings
            .iter()
            .rev()
            .find(|own| !own.repository && own.key == key)
            .map(|own| path_from(own.value.as_deref().unwrap_or(b"")))
            .transpose()
    };
    let general = own("protocol.allow")?;
    if general.is_none() {
        overrides.insert("protocol.allow".to_string(), "never".into());
    }
    for (name, usual) in KNOWN_PROTOCOLS {
        let key = format!("protocol.{name}.allow");
        let is_barred = settings
            .iter()
            .any(|setting| setting.key == key && setting.value.as_deref() == Some(b"never"));
        let value = if name == "file" && !is_local {
            "never".into()
        } else if is_barred || own(&key)?.is_some() {
            continue;
        } else {
            general.clone().map_or_else(|| usual.into(), Into::into)
        };
        overrides.insert(key, value);
    }
    Ok(())
}

fn overrides(settings: &[Setting]) -> anyhow::Result<BTreeMap<String, OsString>> {
    let mut overrides = BTreeMap::new();
    for setting in settings {
        let key = &setting.key;
        if !setting.repository
            || setting.file.is_none()
            || Git::REVIEW_BASE_CONFIG
                .iter()
                .any(|(fixed, _)| fixed.eq_ignore_ascii_case(key))
        {
            continue;
        }
        let (section, name) = section_and_name(key);
        let plain = format!("{section}.{name}");
        let own = |key: &str| {
            settings
                .iter()
                .rev()
                .find(|own| !own.repository && own.key == key)
        };
        match rule(key, setting.value.as_deref().unwrap_or(b"true")) {
            Rule::Keep => {}
            Rule::Refuse => {
                let same = |own: &Setting| {
                    !own.repository
                        && (own.key == *key || own.key == plain)
                        && own.value == setting.value
                };
                if !settings.iter().any(same) {
                    bail!(
                        "This repository brings its own {plain} setting, which decides how Git connects or which program it starts, so nothing was fetched. If you trust it, move it to your own settings with `git config --global`"
                    );
                }
            }
            Rule::Reset("") if setting.value.as_ref().is_some_and(Vec::is_empty) => {}
            Rule::Reset(value) => {
                let value = match own(key).or_else(|| own(&plain)) {
                    Some(own) => {
                        path_from(own.value.as_deref().unwrap_or(b"true"))?.into_os_string()
                    }
                    None => value.into(),
                };
                overrides.insert(key.clone(), value);
            }
        }
    }
    Ok(overrides)
}

fn section_and_name(key: &str) -> (&str, &str) {
    let (section, rest) = key.split_once('.').unwrap_or((key, ""));
    (
        section,
        rest.rsplit_once('.').map_or(rest, |(_, name)| name),
    )
}

/// The settings a repository may bring to a fetch. A setting without a rule
/// is emptied, so that a new or unknown one has no effect.
fn rule(key: &str, value: &[u8]) -> Rule {
    use Rule::{Keep, Refuse, Reset};
    let (section, name) = section_and_name(key);
    match (section, name) {
        (
            "advice" | "author" | "branch" | "color" | "commitgraph" | "committer" | "extensions"
            | "feature" | "fsck" | "include" | "includeif" | "index" | "maintenance" | "pack"
            | "push" | "reftable" | "ssh" | "submodule" | "user",
            _,
        ) => Keep,

        (
            "http",
            "proxy" | "cookiefile" | "sslcert" | "sslkey" | "sslcainfo" | "sslcapath"
            | "proxysslcert" | "proxysslkey" | "proxysslcainfo" | "pinnedpubkey" | "curloptresolve",
        )
        | ("credential", "helper")
        | ("remote", "proxy" | "vcs")
        | ("core", "gitproxy")
        | ("gc", "recentobjectshook") => {
            if value.is_empty() {
                Keep
            } else {
                Refuse
            }
        }

        (
            "remote",
            "url" | "pushurl" | "fetch" | "push" | "pushdefault" | "mirror" | "prune" | "prunetags"
            | "tagopt" | "skipdefaultupdate" | "skipfetchall" | "promisor" | "partialclonefilter"
            | "followremotehead" | "serveroption" | "proxyauthmethod" | "uploadpack"
            | "receivepack",
        )
        | ("url", "insteadof" | "pushinsteadof")
        | ("credential", "username" | "usehttppath" | "interactive" | "provider")
        | ("protocol", "version")
        | ("gc", _) => Keep,

        ("http", "sslverify" | "schannelcheckrevoke")
        | ("credential", "sanitizeprompt" | "protectprotocol") => Reset("true"),
        ("http", "followredirects") => Reset("initial"),
        ("http", "emptyauth") => Reset("auto"),
        ("http", "delegation" | "proactiveauth") | ("promisor", "acceptfromserver") => {
            Reset("none")
        }
        ("http", "savecookies") | ("transfer", "bundleuri") => Reset("false"),
        (
            "http",
            "extraheader"
            | "postbuffer"
            | "lowspeedlimit"
            | "lowspeedtime"
            | "version"
            | "useragent"
            | "maxrequests"
            | "minsessions"
            | "noepsv"
            | "keepaliveidle"
            | "keepaliveinterval"
            | "keepalivecount"
            | "proxyauthmethod"
            | "sslbackend"
            | "schannelusesslcainfo"
            | "sslcerttype"
            | "sslkeytype",
        ) => Keep,

        ("protocol", "allow") if value == b"never" => Keep,
        ("protocol", "allow") => Reset("never"),
        ("fetch", "bundleuri" | "bundlecreationtoken" | "uriprotocols") => Reset(""),
        ("fetch" | "transfer", _) => Keep,

        ("core", "sshcommand") => Reset("ssh -o BatchMode=yes"),
        (
            "core",
            "abbrev"
            | "alternaterefsprefixes"
            | "autocrlf"
            | "bare"
            | "bigfilethreshold"
            | "checkroundtripencoding"
            | "checkstat"
            | "commentchar"
            | "commentstring"
            | "commitgraph"
            | "compression"
            | "createobject"
            | "deltabasecachelimit"
            | "disambiguate"
            | "eol"
            | "filemode"
            | "filesreflocktimeout"
            | "fsmonitorhookversion"
            | "fsync"
            | "fsyncmethod"
            | "fsyncobjectfiles"
            | "hidedotfiles"
            | "ignorecase"
            | "ignorestat"
            | "logallrefupdates"
            | "longpaths"
            | "loosecompression"
            | "maxtreedepth"
            | "multipackindex"
            | "notesref"
            | "packedgitlimit"
            | "packedgitwindowsize"
            | "packedrefstimeout"
            | "precomposeunicode"
            | "prefersymlinkrefs"
            | "preloadindex"
            | "protecthfs"
            | "protectntfs"
            | "quotepath"
            | "repositoryformatversion"
            | "safecrlf"
            | "sharedrepository"
            | "sparsecheckout"
            | "sparsecheckoutcone"
            | "splitindex"
            | "symlinks"
            | "trustctime"
            | "untrackedcache"
            | "usereplacerefs"
            | "warnambiguousrefs"
            | "whitespace"
            | "worktree",
        ) => Keep,
        _ => Reset(""),
    }
}

/// Whether `remote` is a folder or bundle on this computer. One outside the
/// workspace and the repository is refused.
fn leads_to_local_files(
    workspace: &Path,
    folder: &Path,
    remote: &str,
    layout: &Layout,
    settings: &[Setting],
) -> anyhow::Result<bool> {
    const UNCLEAR: &str = "Cannot tell where this remote leads, so nothing was fetched";
    let group = format!("remotes.{remote}");
    if settings.iter().any(|setting| setting.key == group) {
        bail!(
            "'{remote}' is also the name of a group of remotes, so it is not clear which one to fetch from. Rename the remote or remove the {group} setting"
        );
    }
    let url = format!("remote.{remote}.url");
    if settings.iter().any(|setting| {
        setting.key == url
            && setting
                .value
                .as_deref()
                .is_some_and(|value| value.contains(&b'\n'))
    }) {
        bail!(UNCLEAR);
    }
    let mut command = Git::review_base(folder)?;
    command.args(["remote", "get-url", "--all", remote]);
    let output = run_bounded_git_with_timeout(&mut command, "remote", Git::REVIEW_CONFIG_TIMEOUT)
        .context("Failed to look up the remote")?;
    let addresses = String::from_utf8(output.stdout).context(UNCLEAR)?;
    if !output.status.success() || addresses.trim().is_empty() {
        bail!(UNCLEAR);
    }
    let mut places = vec![
        layout.home.clone(),
        layout.git_dir.clone(),
        layout.common_dir.clone(),
    ];
    places.extend(workspace.canonicalize().ok());
    let mut local = false;
    for address in addresses.split('\n').filter(|line| !line.is_empty()) {
        let Some(path) = local_path(address, cfg!(windows)) else {
            continue;
        };
        local = true;
        let found = !path.starts_with('~')
            && !(address.starts_with("file://") && address.contains('%'))
            && stays_inside(&layout.home, &path, &places)?;
        if !found {
            bail!(
                "The remote '{remote}' is a folder on this computer that is not a repository inside the workspace ({path}), so nothing was fetched. If you want its history here, run the fetch yourself"
            );
        }
    }
    Ok(local)
}

/// The path that Git would open for `address`, unless it leads to a server.
fn local_path(address: &str, windows: bool) -> Option<String> {
    let has_drive = |path: &str| {
        windows
            && path.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            && path.as_bytes().get(1) == Some(&b':')
    };
    if let Some(rest) = address.strip_prefix("file://") {
        return Some(match rest.strip_prefix('/') {
            Some(path) if has_drive(path) => path.to_string(),
            None if !has_drive(rest) => format!("//{rest}"),
            _ => rest.to_string(),
        });
    }
    let server = address
        .find(':')
        .is_some_and(|colon| address.find('/').is_none_or(|slash| colon < slash));
    (!server || has_drive(address)).then(|| address.to_string())
}

/// Whether the repository or bundle at `path`, seen from `home`, keeps its
/// files in `places`. Git also tries `path` with `.git` at the end.
fn stays_inside(home: &Path, path: &str, places: &[PathBuf]) -> anyhow::Result<bool> {
    let path = match path.trim_end_matches('/') {
        "" => path,
        trimmed => trimmed,
    };
    let Ok(target) = home.join(path).canonicalize() else {
        return Ok(false);
    };
    let may_exist = |path: &Path| {
        std::fs::symlink_metadata(path).map_or_else(|error| !says_gone(&error), |_| true)
    };
    if target.is_file() {
        return Ok(within(&target, places) && is_bundle(&target));
    }
    if may_exist(&target.join(".git")) {
        let (layout, _) = checked_repository(&target, crate::git_work_tree::SETTINGS)?;
        return Ok(layout.is_some_and(|layout| {
            layout.home == target
                && within(&layout.git_dir, places)
                && within(&layout.common_dir, places)
        }));
    }
    if !within(&target, places)
        || !target.join("HEAD").is_file()
        || [home.join(format!("{path}.git")), target.join("commondir")]
            .iter()
            .any(|other| may_exist(other))
    {
        return Ok(false);
    }
    ensure_links_stay([&target, &target], places)?;
    Ok(true)
}

fn is_bundle(path: &Path) -> bool {
    use std::io::Read;
    let mut start = [0_u8; 16];
    std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut start))
        .is_ok()
        && matches!(&start, b"# v2 git bundle\n" | b"# v3 git bundle\n")
}

#[cfg(test)]
mod tests {
    use super::{Rule, Setting, allow_known_protocols, local_path, overrides, rule};
    use crate::{ExternalTool, Git};
    use std::path::{Path, PathBuf};

    fn git(dir: &Path, args: &[&str]) -> String {
        let output = Git::output(args, dir).expect("git spawns");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    fn repository(folder: PathBuf) -> PathBuf {
        std::fs::create_dir_all(&folder).expect("folder");
        git(&folder, &["init", "-q"]);
        git(&folder, &["config", "user.name", "t"]);
        git(&folder, &["config", "user.email", "t@example.test"]);
        std::fs::write(folder.join("file.txt"), "one\n").expect("file");
        git(&folder, &["add", "file.txt"]);
        git(&folder, &["commit", "-qm", "initial"]);
        folder
    }

    fn setting(repository: bool, key: &str, value: &str) -> Setting {
        Setting {
            repository,
            key: key.to_string(),
            file: Some(PathBuf::from("config")),
            value: Some(value.as_bytes().to_vec()),
        }
    }

    #[test]
    fn repository_settings_that_choose_connections_stop_a_fetch() {
        if !Git::available() {
            return;
        }
        let root = tempfile::tempdir().expect("root");
        let project = repository(root.path().join("project"));
        git(
            &project,
            &["remote", "add", "origin", "https://example.test/repo"],
        );
        for (key, named) in [
            ("http.cookieFile", "http.cookiefile"),
            ("http.https://example.test/.cookieFile", "http.cookiefile"),
            ("http.sslCAInfo", "http.sslcainfo"),
            ("http.https://example.test/.sslKey", "http.sslkey"),
            ("http.proxy", "http.proxy"),
            ("remote.origin.proxy", "remote.proxy"),
            ("remote.origin.vcs", "remote.vcs"),
            ("credential.helper", "credential.helper"),
            (
                "credential.https://example.test.helper",
                "credential.helper",
            ),
            ("core.gitProxy", "core.gitproxy"),
            ("gc.recentObjectsHook", "gc.recentobjectshook"),
        ] {
            git(&project, &["config", key, "chosen-by-the-repository"]);
            let error = Git::fetch_command(&project, &project, "origin")
                .expect_err(key)
                .to_string();
            assert!(error.contains(named), "{key}: {error}");
            assert!(error.contains("git config --global"), "{key}: {error}");
            git(&project, &["config", "--unset", key]);
        }
        Git::fetch_command(&project, &project, "origin").expect("plain repository");
    }

    #[test]
    fn repository_settings_a_fetch_does_not_need_have_no_effect() {
        if !Git::available() {
            return;
        }
        let root = tempfile::tempdir().expect("root");
        let project = repository(root.path().join("project"));
        git(
            &project,
            &["remote", "add", "origin", "https://example.test/repo"],
        );
        let cases = [
            ("http.saveCookies", "true"),
            ("http.https://example.test/.saveCookies", "true"),
            ("http.sslVerify", "false"),
            ("http.https://example.test/.sslVerify", "false"),
            ("core.askPass", "chosen-by-the-repository"),
            ("core.unsetenvvars", "GIT_CONFIG_COUNT"),
            ("credential.plaintextStorePath", "chosen-by-the-repository"),
            ("fetch.bundleURI", "chosen-by-the-repository"),
            ("hook.any.command", "chosen-by-the-repository"),
            ("some.new.setting", "chosen-by-the-repository"),
            ("maintenance.auto", "true"),
            ("gc.auto", "1"),
        ];
        for (key, value) in cases {
            git(&project, &["config", key, value]);
        }
        let kept = [
            (
                "http.https://example.test/.extraHeader",
                "Authorization: basic x",
            ),
            ("remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*"),
            ("fetch.prune", "true"),
            ("commitGraph.generationVersion", "2"),
        ];
        for (key, value) in kept {
            git(&project, &["config", key, value]);
        }
        let in_effect = |key: &str| {
            let output = Git::fetch_command(&project, &project, "origin")
                .expect("fetch command")
                .args(["config", "--get", key])
                .output()
                .expect("config");
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        };
        for (key, value) in cases {
            assert_ne!(in_effect(key), value, "{key}");
        }
        for (key, value) in kept {
            assert_eq!(in_effect(key), value, "{key}");
        }
        assert_eq!(in_effect("protocol.file.allow"), "never");
    }

    #[test]
    fn the_persons_own_settings_stay_in_effect() {
        let settings = [
            setting(false, "credential.helper", "store"),
            setting(false, "credential.helper", "manager"),
            setting(false, "http.proxy", "http://proxy.test"),
            setting(false, "http.sslverify", "false"),
            setting(false, "core.askpass", "/own/askpass"),
        ];
        assert!(overrides(&settings).expect("own settings").is_empty());

        let mut both = settings.into_iter().collect::<Vec<_>>();
        both.push(setting(true, "credential.helper", "store"));
        both.push(setting(true, "core.askpass", "other"));
        both.push(setting(
            true,
            "http.https://example.test/.sslverify",
            "true",
        ));
        let overrides = overrides(&both).expect("same helper");
        assert_eq!(overrides["core.askpass"], "/own/askpass");
        assert_eq!(overrides["http.https://example.test/.sslverify"], "false");
        assert_eq!(overrides.len(), 2);

        both.push(setting(true, "http.proxy", "http://other.test"));
        assert!(super::overrides(&both).is_err());
    }

    #[test]
    fn a_setting_without_a_rule_is_emptied() {
        for key in [
            "core.somethingnew",
            "http.somethingnew",
            "http.https://example.test/.somethingnew",
            "remote.origin.somethingnew",
            "credential.trace",
            "newsection.key",
        ] {
            assert_eq!(rule(key, b"value"), Rule::Reset(""), "{key}");
        }
        assert_eq!(rule("protocol.ext.allow", b"always"), Rule::Reset("never"));
        assert_eq!(rule("protocol.http.allow", b"never"), Rule::Keep);
    }

    #[test]
    fn a_projects_own_push_setting_does_not_stop_a_fetch() {
        if !Git::available() {
            return;
        }
        let root = tempfile::tempdir().expect("root");
        let project = repository(root.path().join("project"));
        repository(project.join("inside"));
        git(&project, &["remote", "add", "origin", "inside"]);
        for (key, value) in [("push.default", "current"), ("core.longpaths", "true")] {
            git(&project, &["config", key, value]);
            assert_eq!(rule(key, value.as_bytes()), Rule::Keep, "{key}");
        }
        let output = Git::fetch_command(&project, &project, "origin")
            .expect("fetch command")
            .args(["fetch", "-q", "origin"])
            .output()
            .expect("fetch");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn only_known_ways_to_connect_are_open() {
        let allowed = |settings: &[Setting], is_local: bool| {
            let mut found = overrides(settings).expect("settings");
            allow_known_protocols(settings, is_local, &mut found).expect("protocols");
            move |key: &str| {
                found
                    .get(key)
                    .map(|value| value.to_string_lossy().to_string())
            }
        };
        let plain = allowed(&[], false);
        for (key, value) in [
            ("protocol.allow", "never"),
            ("protocol.file.allow", "never"),
            ("protocol.git.allow", "always"),
            ("protocol.http.allow", "always"),
            ("protocol.https.allow", "always"),
            ("protocol.ssh.allow", "always"),
        ] {
            assert_eq!(plain(key).as_deref(), Some(value), "{key}");
        }
        assert_eq!(
            allowed(&[], true)("protocol.file.allow").as_deref(),
            Some("user")
        );

        let chosen = [
            setting(true, "protocol.allow", "always"),
            setting(true, "protocol.zzz.allow", "always"),
            setting(true, "protocol.http.allow", "never"),
        ];
        let chosen = allowed(&chosen, false);
        assert_eq!(chosen("protocol.allow").as_deref(), Some("never"));
        assert_eq!(chosen("protocol.zzz.allow").as_deref(), Some("never"));
        assert_eq!(chosen("protocol.http.allow"), None);

        let own = [
            setting(false, "protocol.zzz.allow", "always"),
            setting(false, "protocol.ssh.allow", "never"),
        ];
        let own = allowed(&own, false);
        assert_eq!(own("protocol.allow").as_deref(), Some("never"));
        assert_eq!(own("protocol.zzz.allow"), None);
        assert_eq!(own("protocol.ssh.allow"), None);

        let general = allowed(&[setting(false, "protocol.allow", "user")], false);
        assert_eq!(general("protocol.allow"), None);
        assert_eq!(general("protocol.https.allow").as_deref(), Some("user"));
        assert_eq!(general("protocol.file.allow").as_deref(), Some("never"));
    }

    #[cfg(unix)]
    #[test]
    fn a_remote_address_does_not_start_an_installed_helper() {
        use std::os::unix::fs::PermissionsExt;
        if !Git::available() {
            return;
        }
        let root = tempfile::tempdir().expect("root");
        let project = repository(root.path().join("project"));
        let programs = root.path().join("programs");
        std::fs::create_dir(&programs).expect("programs");
        let helper = programs.join("git-remote-zzz");
        let started = root.path().join("started");
        let script = format!("#!/bin/sh\n: > '{}'\nexit 1\n", started.display());
        std::fs::write(&helper, script).expect("helper");
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).expect("mode");
        let mut search = vec![programs];
        search.extend(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        ));
        let search = std::env::join_paths(search).expect("search path");
        git(&project, &["remote", "add", "origin", "zzz::x"]);
        let plain = Git::review_base(&project)
            .expect("git")
            .env("PATH", &search)
            .args(["fetch", "-q", "origin"])
            .output()
            .expect("fetch");
        assert!(!plain.status.success());
        assert!(started.exists(), "the helper must be found");
        std::fs::remove_file(&started).expect("reset");
        for address in ["zzz::x", "zzz://x", "fd::7", "ext::true"] {
            git(&project, &["remote", "set-url", "origin", address]);
            let output = Git::fetch_command(&project, &project, "origin")
                .expect("fetch command")
                .env("PATH", &search)
                .args(["fetch", "-q", "origin"])
                .output()
                .expect("fetch");
            let error = String::from_utf8_lossy(&output.stderr);
            assert!(error.contains("not allowed"), "{address}: {error}");
            assert!(!started.exists(), "{address}");
        }
    }

    #[test]
    fn a_remote_folder_must_be_inside_the_workspace() {
        if !Git::available() {
            return;
        }
        let root = tempfile::tempdir().expect("root");
        let outside = repository(root.path().join("outside"));
        let project = repository(root.path().join("project"));
        let inside = repository(project.join("inside"));
        git(&project, &["clone", "-q", "--bare", "inside", "bare.git"]);
        git(
            &inside,
            &["bundle", "create", "-q", "../all.bundle", "HEAD"],
        );
        git(
            &outside,
            &["bundle", "create", "-q", "../out.bundle", "HEAD"],
        );
        let redirected = project.join("redirected");
        std::fs::create_dir(&redirected).expect("redirected");
        std::fs::write(redirected.join(".git"), "gitdir: ../../outside/.git\n").expect("entry");
        std::fs::create_dir(project.join("not-a-repository")).expect("folder");
        std::fs::create_dir(project.join("~")).expect("tilde");
        git(&project, &["config", "url.../outside.insteadOf", "short:"]);
        git(&project, &["remote", "add", "origin", "inside"]);

        let answer = |url: &str| {
            git(&project, &["remote", "set-url", "origin", url]);
            Git::fetch_command(&project, &project, "origin")
        };
        let absolute = inside.display().to_string();
        for url in [
            "inside",
            "./inside/",
            "bare.git",
            "all.bundle",
            absolute.as_str(),
        ] {
            let output = answer(url)
                .unwrap_or_else(|error| panic!("{url}: {error:#}"))
                .args(["fetch", "-q", "origin", "HEAD"])
                .output()
                .expect("fetch");
            assert!(
                output.status.success(),
                "{url}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        let absolute = outside.display().to_string();
        let as_url = format!("file://{absolute}");
        for url in [
            absolute.as_str(),
            as_url.as_str(),
            "../outside",
            "../out.bundle",
            "short:",
            "redirected",
            "not-a-repository",
            "missing",
            "~/repository",
            "file:///%6Fther",
        ] {
            assert!(answer(url).is_err(), "{url}");
        }

        git(&project, &["remote", "set-url", "origin", "inside"]);
        git(&project, &["config", "remotes.origin", "origin other"]);
        assert!(Git::fetch_command(&project, &project, "origin").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_remote_folder_may_not_lead_outside_through_links() {
        use std::os::unix::fs::symlink;
        if !Git::available() {
            return;
        }
        let root = tempfile::tempdir().expect("root");
        let outside = repository(root.path().join("outside"));
        let project = repository(root.path().join("project"));
        symlink(&outside, project.join("linked")).expect("link");
        std::fs::create_dir(project.join("pair")).expect("pair");
        symlink(&outside, project.join("pair.git")).expect("link");
        let refs = repository(project.join("refs-linked")).join(".git/refs/heads");
        std::fs::remove_dir_all(&refs).expect("refs");
        symlink(outside.join(".git/refs/heads"), &refs).expect("link");
        git(&project, &["remote", "add", "origin", "linked"]);
        for url in ["linked", "pair", "refs-linked"] {
            git(&project, &["remote", "set-url", "origin", url]);
            assert!(
                Git::fetch_command(&project, &project, "origin").is_err(),
                "{url}"
            );
        }
    }

    #[test]
    fn a_linked_worktree_may_fetch_from_its_main_folder() {
        if !Git::available() {
            return;
        }
        let root = tempfile::tempdir().expect("root");
        let project = repository(root.path().join("project"));
        let linked = root.path().join("linked");
        let path = linked.display().to_string();
        git(&project, &["worktree", "add", "-q", &path]);
        let main = project.display().to_string();
        git(&project, &["remote", "add", "origin", &main]);
        let output = Git::fetch_command(&linked, &linked, "origin")
            .expect("own repository")
            .args(["fetch", "-q", "origin"])
            .output()
            .expect("fetch");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn addresses_are_told_apart_as_git_does() {
        for (address, windows, path) in [
            ("https://example.test/x", false, None),
            ("git@example.test:x/y", false, None),
            ("host:x", true, None),
            ("/srv/x", false, Some("/srv/x")),
            ("../x:y", false, Some("../x:y")),
            ("file:///srv/x", false, Some("/srv/x")),
            ("file://srv/x", false, Some("//srv/x")),
            ("C:/x", false, None),
            ("C:/x", true, Some("C:/x")),
            (r"C:\x", true, Some(r"C:\x")),
            (r"\\server\x", true, Some(r"\\server\x")),
            ("file:///C:/x", true, Some("C:/x")),
        ] {
            assert_eq!(local_path(address, windows).as_deref(), path, "{address}");
        }
    }
}
