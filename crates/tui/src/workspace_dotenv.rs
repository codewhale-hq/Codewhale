//! Workspace `.env` credentials and the folder-trust notes shown at launch.

use std::collections::BTreeSet;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use codewhale_localization::{MessageId, resolve_locale, tr};

const MAX_WORKSPACE_DOTENV_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Default)]
pub(crate) struct WorkspaceDotenvReport {
    path: PathBuf,
    pub(crate) loaded: BTreeSet<String>,
    pub(crate) ignored: BTreeSet<String>,
}

/// Load the narrow, data-plane subset of a workspace `.env` before Tokio.
///
/// Repository content is not product authority. In particular, a committed
/// `.env` must not be able to redirect `CODEWHALE_HOME`, config/profile files,
/// MCP servers, plugin trust, executable lookup, sandbox/approval posture, or
/// network destinations. Shell-exported values and config/CLI arguments remain
/// the explicit surfaces for those controls.
pub(crate) fn load_at_startup(workspace: &Path) {
    for note in untrusted_folder_notes(workspace, true) {
        eprintln!("{note}");
    }
    if !dotenv_is_trusted(workspace) {
        return;
    }
    match load_workspace_dotenv_credentials(workspace) {
        Ok(Some(report)) if !report.ignored.is_empty() => {
            eprintln!(
                "Codewhale ignored non-credential settings in {}: {}. Use config.toml, CLI flags, or the launching shell for control settings.",
                report.path.display(),
                display_env_key_set(&report.ignored)
            );
        }
        Ok(_) => {}
        Err(error) => {
            // The error intentionally contains no file contents or parsed
            // values. A malformed or unsafe workspace file fails closed while
            // shell/config credentials remain available.
            eprintln!("Codewhale did not load workspace .env: {error}");
        }
    }
}

/// Trust in the folder that holds the `.env` also covers work started in its
/// subfolders, such as a Fleet task with its own root.
pub(crate) fn dotenv_is_trusted(workspace: &Path) -> bool {
    use codewhale_runtime::config::is_workspace_trusted;
    is_workspace_trusted(workspace)
        || find_workspace_dotenv(workspace)
            .ok()
            .flatten()
            .and_then(|path| path.parent().map(is_workspace_trusted))
            .unwrap_or(false)
}

fn untrusted_note(id: MessageId, values: &[(&str, &str)]) -> String {
    let settings =
        codewhale_runtime::settings::Settings::load_persisted_read_only().unwrap_or_default();
    let locale = resolve_locale(&settings.locale);
    let mut note = tr(locale, id).into_owned();
    for (name, value) in values {
        note = note.replacen(name, value, 1);
    }
    format!("{note} {}", tr(locale, MessageId::TrustStartupSteps))
}

pub(crate) fn untrusted_folder_notes(workspace: &Path, project_config: bool) -> Vec<String> {
    if !project_config || codewhale_runtime::config::is_workspace_trusted(workspace) {
        return Vec::new();
    }
    let mut notes = Vec::new();
    match find_workspace_dotenv(workspace) {
        Ok(Some(_)) if dotenv_is_trusted(workspace) => {}
        Ok(Some(path)) => match read_workspace_dotenv(&path) {
            Ok((_, credentials)) if credentials.is_empty() => {}
            Ok((_, credentials)) => {
                let keys =
                    display_env_key_set(&credentials.into_iter().map(|(key, _)| key).collect());
                notes.push(untrusted_note(
                    MessageId::TrustStartupKeys,
                    &[("{keys}", &keys), ("{path}", &path.display().to_string())],
                ));
            }
            Err(_) => notes.push(untrusted_note(
                MessageId::TrustStartupEnv,
                &[("{path}", &path.display().to_string())],
            )),
        },
        Ok(None) => {}
        Err(error) => notes.push(format!("Codewhale did not load workspace .env: {error}")),
    }
    if let Some(name) = codewhale_engine::fleet::store::ignored_workspace_selection(workspace) {
        let name = codewhale_runtime::safe_label::SafeLabel::phrase(&name).to_string();
        notes.push(untrusted_note(
            MessageId::TrustStartupFleet,
            &[("{name}", &name)],
        ));
    }
    if codewhale_engine::fleet::roster::untrusted_folder_has_agent_profiles(workspace) {
        notes.push(untrusted_note(MessageId::TrustStartupAgents, &[]));
    }
    notes
}

fn display_env_key_set(keys: &BTreeSet<String>) -> String {
    const MAX_DISPLAYED: usize = 12;
    let mut labels = keys
        .iter()
        .take(MAX_DISPLAYED)
        .map(|key| {
            if key
                .chars()
                .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
            {
                key.as_str()
            } else {
                "<invalid-name>"
            }
        })
        .collect::<Vec<_>>();
    if keys.len() > MAX_DISPLAYED {
        labels.push("...");
    }
    labels.join(", ")
}

fn load_workspace_dotenv_credentials(workspace: &Path) -> Result<Option<WorkspaceDotenvReport>> {
    let Some(path) = find_workspace_dotenv(workspace)? else {
        return Ok(None);
    };
    load_workspace_dotenv_credentials_from_path(&path).map(Some)
}

/// The nearest `.env` from the resolved launch workspace (`--workspace`, else
/// the current directory) up to its repository root. Searching from the
/// process directory instead would load another tree's credentials when the
/// two differ.
pub(crate) fn find_workspace_dotenv(workspace: &Path) -> Result<Option<PathBuf>> {
    let start = if workspace.is_absolute() {
        workspace.to_path_buf()
    } else {
        std::env::current_dir()
            .context("could not resolve the current workspace")?
            .join(workspace)
    };
    let resolved = if cfg!(windows) {
        std::path::absolute(&start)
    } else {
        start.canonicalize()
    };
    let start = resolved.unwrap_or(start);
    let boundary = start
        .ancestors()
        .find(|ancestor| std::fs::symlink_metadata(ancestor.join(".git")).is_ok())
        .unwrap_or(start.as_path());

    for ancestor in start.ancestors() {
        let candidate = ancestor.join(".env");
        match std::fs::symlink_metadata(&candidate) {
            Ok(_) => return Ok(Some(candidate)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(anyhow!(
                    "could not inspect {}: {error}",
                    candidate.display()
                ));
            }
        }
        if ancestor == boundary {
            break;
        }
    }
    Ok(None)
}

pub(crate) fn load_workspace_dotenv_credentials_from_path(
    path: &Path,
) -> Result<WorkspaceDotenvReport> {
    let (mut report, credentials) = read_workspace_dotenv(path)?;
    for (key, value) in credentials {
        // SAFETY: this loader runs synchronously in `main` before the runtime
        // owner or Tokio workers are spawned. No concurrent environment reader
        // exists inside Codewhale, and later startup code treats this process
        // environment as immutable.
        unsafe { std::env::set_var(&key, value) };
        report.loaded.insert(key);
    }
    Ok(report)
}

fn read_workspace_dotenv(path: &Path) -> Result<(WorkspaceDotenvReport, Vec<(String, String)>)> {
    let contents = read_stable_workspace_dotenv(path)?;
    let text = std::str::from_utf8(&contents)
        .map_err(|_| anyhow!("{} is not valid UTF-8", path.display()))?;
    if dotenv_has_variable_expansion(text) {
        bail!(
            "{} uses variable expansion; workspace .env values must be literal to prevent ambient-secret substitution",
            path.display()
        );
    }

    let mut report = WorkspaceDotenvReport {
        path: path.to_path_buf(),
        ..WorkspaceDotenvReport::default()
    };
    let entries = dotenvy::from_read_iter(std::io::Cursor::new(contents))
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|_| anyhow!("{} could not be parsed safely", path.display()))?;
    let mut credentials: Vec<(String, String)> = Vec::new();
    for (key, value) in entries {
        if !is_workspace_dotenv_credential_key(&key) {
            report.ignored.insert(key);
        } else if std::env::var_os(&key).is_none()
            && !credentials.iter().any(|(seen, _)| *seen == key)
        {
            credentials.push((key, value));
        }
    }
    Ok((report, credentials))
}

pub(crate) fn is_workspace_dotenv_credential_key(key: &str) -> bool {
    codewhale_config::provider::providers_sorted_for_display()
        .into_iter()
        .any(|provider| provider.env_vars().contains(&key))
        || codewhale_runtime::config::is_dedicated_search_key_env(key)
        || matches!(
            key,
            "DEEPSEEK_SEARCH_API_KEY" | "DEEPSEEK_SANDBOX_API_KEY" | "FIRECRAWL_API_KEY"
        )
}

fn dotenv_has_variable_expansion(contents: &str) -> bool {
    let mut escaped = false;
    let mut single_quoted = false;
    let mut double_quoted = false;
    let mut comment = false;

    for ch in contents.chars() {
        if comment {
            // Reject expansion markers even in comments. This is deliberately
            // conservative, and ignoring other comment text prevents an
            // unmatched quote there from changing how the next line is read.
            if ch == '$' {
                return true;
            }
            if ch == '\n' {
                comment = false;
                escaped = false;
            }
            continue;
        }
        if single_quoted {
            if ch == '\'' {
                single_quoted = false;
            }
            continue;
        }
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '\'' && !double_quoted {
            single_quoted = true;
            continue;
        }
        if ch == '"' {
            double_quoted = !double_quoted;
            continue;
        }
        if ch == '#' && !double_quoted {
            comment = true;
            continue;
        }
        if ch == '$' {
            return true;
        }
    }
    false
}

fn read_stable_workspace_dotenv(path: &Path) -> Result<Vec<u8>> {
    let mut file = open_workspace_dotenv_without_following_links(path)?;
    let metadata = file
        .metadata()
        .map_err(|error| anyhow!("could not inspect {}: {error}", path.display()))?;
    if !metadata.is_file() {
        bail!("{} is not a regular file", path.display());
    }
    if workspace_dotenv_has_multiple_links(&file, &metadata)? {
        bail!(
            "{} has multiple filesystem links, not a unique workspace-owned file",
            path.display()
        );
    }
    if metadata.len() > MAX_WORKSPACE_DOTENV_BYTES {
        bail!(
            "{} exceeds the {} byte workspace .env limit",
            path.display(),
            MAX_WORKSPACE_DOTENV_BYTES
        );
    }

    let mut contents = Vec::with_capacity(metadata.len() as usize);
    (&mut file)
        .take(MAX_WORKSPACE_DOTENV_BYTES + 1)
        .read_to_end(&mut contents)
        .map_err(|error| anyhow!("could not read {}: {error}", path.display()))?;
    if contents.len() as u64 > MAX_WORKSPACE_DOTENV_BYTES {
        bail!(
            "{} exceeds the {} byte workspace .env limit",
            path.display(),
            MAX_WORKSPACE_DOTENV_BYTES
        );
    }
    Ok(contents)
}

#[cfg(unix)]
fn workspace_dotenv_has_multiple_links(
    _file: &std::fs::File,
    metadata: &std::fs::Metadata,
) -> Result<bool> {
    use std::os::unix::fs::MetadataExt;

    Ok(metadata.nlink() > 1)
}

#[cfg(windows)]
fn workspace_dotenv_has_multiple_links(
    file: &std::fs::File,
    _metadata: &std::fs::Metadata,
) -> Result<bool> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };

    let mut information = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `file` owns a live kernel handle for the already-open `.env`;
    // `information` remains writable for the duration of this synchronous
    // call. No path lookup or re-open occurs here.
    unsafe {
        GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut information)
            .map_err(|error| anyhow!("could not inspect workspace .env link count: {error}"))?;
    }
    Ok(information.nNumberOfLinks > 1)
}

#[cfg(not(any(unix, windows)))]
fn workspace_dotenv_has_multiple_links(
    _file: &std::fs::File,
    _metadata: &std::fs::Metadata,
) -> Result<bool> {
    Ok(false)
}

#[cfg(unix)]
fn open_workspace_dotenv_without_following_links(path: &Path) -> Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;

    std::fs::OpenOptions::new()
        .read(true)
        // `O_NONBLOCK` is inert for regular files but prevents a FIFO named
        // `.env` from hanging startup before the metadata check can reject it.
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|error| anyhow!("could not securely open {}: {error}", path.display()))
}

#[cfg(windows)]
fn open_workspace_dotenv_without_following_links(path: &Path) -> Result<std::fs::File> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};

    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|error| anyhow!("could not securely open {}: {error}", path.display()))?;
    let metadata = file
        .metadata()
        .map_err(|error| anyhow!("could not inspect {}: {error}", path.display()))?;
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        bail!(
            "{} is a reparse point, not a workspace-owned file",
            path.display()
        );
    }
    Ok(file)
}

#[cfg(not(any(unix, windows)))]
fn open_workspace_dotenv_without_following_links(path: &Path) -> Result<std::fs::File> {
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|error| anyhow!("could not inspect {}: {error}", path.display()))?;
    if metadata.file_type().is_symlink() {
        bail!(
            "{} is a symbolic link, not a workspace-owned file",
            path.display()
        );
    }
    std::fs::File::open(path)
        .map_err(|error| anyhow!("could not securely open {}: {error}", path.display()))
}
