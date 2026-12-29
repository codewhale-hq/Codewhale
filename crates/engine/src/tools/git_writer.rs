use super::spec::{ToolContext, ToolError};
use codewhale_runtime::workspace_lease::{LeaseAttempt, WorkspaceDriveLease};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::OwnedMutexGuard;

pub(super) type Guards = Arc<Vec<(WorkspaceDriveLease, OwnedMutexGuard<()>)>>;

async fn checkout_roots(
    dirs: Vec<PathBuf>,
) -> Result<std::collections::BTreeSet<PathBuf>, ToolError> {
    tokio::task::spawn_blocking(move || {
        let root = |dir: &Path| -> Result<Option<PathBuf>, ToolError> {
            let failed = |error: std::io::Error| {
                unavailable(format!("cannot inspect write directory {dir:?}: {error}"))
            };
            for ancestor in dir.ancestors() {
                match ancestor.canonicalize() {
                    Ok(existing) => {
                        if !existing.metadata().map_err(failed)?.is_dir() {
                            return Err(unavailable(format!(
                                "write path {ancestor:?} is not a directory"
                            )));
                        }
                        for parent in existing.ancestors() {
                            match std::fs::symlink_metadata(parent.join(".git")) {
                                Ok(_) => return Ok(Some(parent.to_path_buf())),
                                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                                Err(error) => return Err(failed(error)),
                            }
                        }
                        return Ok(None);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(failed(error)),
                }
            }
            Err(unavailable("cannot identify checkout"))
        };
        let mut roots = std::collections::BTreeSet::new();
        for dir in dirs {
            if let Some(checkout) = root(&dir)? {
                roots.insert(checkout);
            }
        }
        Ok(roots)
    })
    .await
    .map_err(unavailable)?
}

fn unavailable(error: impl std::fmt::Display) -> ToolError {
    ToolError::execution_failed(format!("Cannot coordinate Git checkout writes: {error}"))
}

pub(super) async fn acquire(
    context: &ToolContext,
    paths: Vec<PathBuf>,
    purpose: &'static str,
) -> Result<Guards, ToolError> {
    let dirs = paths
        .iter()
        .filter_map(|p| p.parent().map(Path::to_path_buf))
        .collect();
    let roots = checkout_roots(dirs).await?;
    let mut guards = Vec::new();
    for checkout in roots {
        let queue = super::file::acquire_checkout_mutation(&checkout, context).await?;
        let label = format!(
            "{} {purpose}",
            codewhale_paths::stable_hex(Path::new(&context.state_namespace))
        );
        let lease = tokio::task::spawn_blocking(move || {
            match WorkspaceDriveLease::try_acquire_writer(&checkout, &label).map_err(unavailable)? {
                LeaseAttempt::Acquired(lease) => Ok(lease),
                LeaseAttempt::Unsupported(reason) => Err(unavailable(reason)),
                LeaseAttempt::Contended => Err(ToolError::execution_failed(
                    "Another session is writing this checkout. Inspect Git status and re-read affected files before retrying. Stage only your own hunks."
                )),
            }
        }).await.map_err(unavailable)??;
        guards.push((lease, queue));
    }
    Ok(Arc::new(guards))
}

use serde_json::{Value, json};

fn is_current(path: &Path, checkout: &Path) -> bool {
    #[cfg(windows)]
    {
        fn normalize(value: &Path) -> String {
            let text = value.to_string_lossy().replace('/', r"\");
            if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
                return format!(r"\\{rest}");
            }
            text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
        }
        normalize(path).eq_ignore_ascii_case(&normalize(checkout))
    }
    #[cfg(not(windows))]
    {
        path == checkout
    }
}

fn inventory(raw: &str, checkout: &Path, dirty: bool, behind: bool, session: &str) -> Value {
    let mut entries = Vec::new();
    let mut linked = None;
    let mut total = 0;
    let mut current = None;
    for record in raw.split("\0\0") {
        let mut fields = record.split('\0');
        let Some(path) = fields
            .next()
            .and_then(|field| field.strip_prefix("worktree "))
        else {
            continue;
        };
        let path = Path::new(path);
        let here = is_current(path, checkout);
        let canonical = total == 0;
        total += 1;
        if here {
            linked = Some(!canonical);
        } else if entries.len() >= 12 {
            continue;
        }
        let mut branch = None;
        let mut locked = false;
        let mut stale = false;
        for field in fields {
            if let Some(name) = field.strip_prefix("branch refs/heads/") {
                branch = Some(name.chars().take(120).collect::<String>());
            }
            locked |= field == "locked" || field.starts_with("locked ");
            stale |= field == "prunable" || field.starts_with("prunable ");
        }
        let row = json!({
            "id":codewhale_paths::stable_hex(path), "current":here, "primary":canonical,
            "branch":branch,"locked":locked,"prunable":stale,"dirty":here.then_some(dirty)
        });
        if here {
            current = Some(row);
        } else {
            entries.push(row);
        }
    }
    if let Some(row) = current {
        entries.insert(0, row);
    }
    let writer = match WorkspaceDriveLease::last_writer(checkout) {
        Ok(Some(holder)) => holder.client.as_deref().and_then(|label| {
            let (owner,purpose) = label.split_once(' ')?;
            (owner.len()==16 && owner.bytes().all(|b| b.is_ascii_hexdigit()) && matches!(purpose,"write"|"edit"|"patch")).then(||json!({
                "session":owner,"same_session":owner==session,"purpose":purpose,
                "last_acquired_ms":holder.since_ms,"expires":"operation completion or process exit",
            }))
        }).unwrap_or(Value::Null),
        Ok(None) => Value::Null,
        Err(_) => json!("unavailable"),
    };
    let mut warnings = Vec::new();
    if linked == Some(true) {
        warnings.push("Linked worktree. Confirm the intended branch before editing.");
    }
    if linked.is_none() {
        warnings.push("Could not identify this checkout in the worktree list.");
    }
    if behind {
        warnings.push("Behind the local upstream reference. Check revisions before editing.");
    }
    if dirty {
        warnings.push("Preserve other edits and stage only your own hunks.");
    }
    json!({
        "worktrees":entries,"total":total,"warnings":warnings,
        "last_native_writer":writer,
        "scope":"Writer history for this checkout only. A record does not prove a live lock. Other worktrees were not scanned."
    })
}

pub(super) async fn status(
    dir: PathBuf,
    dirty: bool,
    behind: bool,
    session: String,
) -> Option<Value> {
    let args = ["worktree", "list", "--porcelain", "-z"]
        .map(String::from)
        .to_vec();
    let output = super::git::run_git_command_async(dir.clone(), args)
        .await
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let checkout = checkout_roots(vec![dir]).await.ok()?.pop_first()?;
    tokio::task::spawn_blocking(move || {
        let raw = std::str::from_utf8(&output.stdout).ok()?;
        Some(inventory(raw, &checkout, dirty, behind, &session))
    })
    .await
    .ok()?
}

#[cfg(all(test, any(unix, windows)))]
mod tests {
    use super::*;
    use crate::tools::file::{WriteFileTool, content_hash};

    #[tokio::test]
    async fn checkout_discovery_names_a_file_blocking_a_nested_write() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let blocker = dir.path().join("blocked");
        std::fs::write(&blocker, "unchanged").unwrap();
        let error = checkout_roots(vec![blocker.join("child")])
            .await
            .unwrap_err();
        assert!(error.to_string().contains("blocked"), "{error}");
        assert_eq!(std::fs::read_to_string(blocker).unwrap(), "unchanged");
    }

    #[tokio::test]
    async fn independent_checkout_writers_preserve_sibling_hunks_and_reject_stale_content() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("example.txt");
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        std::fs::write(&path, "base\n").unwrap();
        let a = ToolContext::new(dir.path()).with_state_namespace("one");
        let b = ToolContext::new(dir.path()).with_state_namespace("two");
        let write = |text: &str| json!({"path":"example.txt","content":text,"expected_hash":content_hash(b"base\n")});
        let (left, right) = tokio::join!(
            WriteFileTool::execute_contract_write(write("first\n"), &a),
            WriteFileTool::execute_contract_write(write("second\n"), &b)
        );
        assert_ne!(left.is_ok(), right.is_ok(), "{left:?} {right:?}");
        let bytes = std::fs::read_to_string(&path).unwrap();
        assert_eq!(bytes, if left.is_ok() { "first\n" } else { "second\n" });
        let resumed = ToolContext::new(dir.path()).with_state_namespace("three");
        super::super::file::EditFileTool::execute_contract_edits(
            json!({
                "path":"example.txt","edits":[{"oldText":bytes,"newText":format!("{bytes}third\n")}]
            }),
            &resumed,
        )
        .await
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            format!("{bytes}third\n")
        );
    }

    #[tokio::test]
    async fn independent_checkout_writers_block_on_foreign_lease_and_recover_on_release() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("example.txt");
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let ctx = ToolContext::new(dir.path()).with_state_namespace("mine");
        let lease =
            WorkspaceDriveLease::try_acquire_writer(dir.path(), "0123456789abcdef patch").unwrap();
        assert!(matches!(lease, LeaseAttempt::Acquired(_)));
        let input = json!({"path":"example.txt","content":"new\n"});
        let result = WriteFileTool::execute_contract_write(input.clone(), &ctx).await;
        assert!(result.unwrap_err().to_string().contains("Another session"));
        assert!(!path.exists());
        drop(lease);
        WriteFileTool::execute_contract_write(input, &ctx)
            .await
            .unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), "new\n");
    }

    #[test]
    fn inventory_warns_for_linked_stale_dirty_checkout_and_omits_sibling_paths() {
        let dir = tempfile::tempdir().unwrap();
        let listing = format!(
            "worktree /private/other\0branch refs/heads/main\0\0worktree {}\0branch refs/heads/topic\0\0",
            dir.path().display()
        );
        let summary = inventory(&listing, dir.path(), true, true, "id");
        assert_eq!(summary["warnings"].as_array().unwrap().len(), 3);
        assert_eq!(summary["worktrees"][0]["branch"], "topic");
        assert_eq!(summary["worktrees"][0]["dirty"], true);
        assert!(summary["worktrees"][1]["dirty"].is_null());
        assert!(!summary.to_string().contains("/private/other"));
    }
}
