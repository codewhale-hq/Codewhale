use super::*;

pub(super) fn validate_execution_id(value: &str, length: usize) -> Result<()> {
    if value.len() != length || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        bail!("Invalid task execution identity");
    }
    Ok(())
}

pub(super) fn execution_lease_path(root: &Path, scope: &str, generation: &str) -> Result<PathBuf> {
    validate_execution_id(scope, 64)?;
    validate_execution_id(generation, 32)?;
    Ok(root
        .join("execution-owners")
        .join(format!("{scope}.{generation}.lock")))
}

#[derive(Debug, thiserror::Error)]
#[error("its owner cannot be determined because the task store at {0} is missing")]
pub(crate) struct MissingExecutionStore(String);

/// Confirm that no process still owns `scope` in the task store at `root`, or
/// the bound task it was admitted for. Missing evidence is an error, never
/// proof that the owner died.
pub(crate) fn ensure_execution_owner_dead(root: &Path, scope: &str, task_id: &str) -> Result<()> {
    validate_execution_id(scope, 64)?;
    validate_preallocated_task_id(task_id)?;
    let owners = root.join("execution-owners");
    let entries = match fs::read_dir(&owners) {
        Err(error)
            if error.kind() == std::io::ErrorKind::NotFound
                && fs::symlink_metadata(root)
                    .is_err_and(|err| err.kind() == std::io::ErrorKind::NotFound) =>
        {
            return Err(MissingExecutionStore(root.display().to_string()).into());
        }
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => bail!(
            "its owner cannot be determined because the task store at {} has no ownership records",
            root.display()
        ),
        Err(error) => {
            return Err(error).with_context(|| {
                format!("its owner cannot be determined from {}", owners.display())
            });
        }
    };
    let mut released = HashSet::new();
    for entry in entries {
        let name = entry
            .context("its owner cannot be determined")?
            .file_name()
            .to_string_lossy()
            .into_owned();
        let Some(generation) = name
            .strip_prefix(scope)
            .and_then(|rest| rest.strip_prefix('.'))
            .and_then(|rest| rest.strip_suffix(".lock"))
        else {
            continue;
        };
        let path = execution_lease_path(root, scope, generation)
            .context("its owner cannot be determined")?;
        if RuntimeProcessOwnerLock::try_acquire_file(&path, false)
            .context("its owner cannot be determined")?
            .is_none()
        {
            bail!("its owner is still running in another runtime");
        }
        released.insert(generation.to_string());
    }
    if released.is_empty() {
        bail!(
            "its owner cannot be determined because the task store at {} has no record of it",
            root.display()
        );
    }
    let task = read_bound_task_file(&root.join("tasks").join(format!("{task_id}.json")), task_id)
        .context("its owner cannot be determined")?;
    if task
        .as_ref()
        .is_some_and(|task| task.status == TaskStatus::Queued)
    {
        bail!(
            "task {task_id} is still queued and can run when its runtime restarts. Finish or cancel it in the original runtime first"
        );
    }
    if let Some(task) = task.filter(|task| task.status == TaskStatus::Running) {
        let bound = task.execution_scope.as_deref() == Some(scope)
            && task
                .execution_generation
                .as_ref()
                .is_some_and(|generation| released.contains(generation));
        if !bound {
            bail!("its owner cannot be determined from the running task {task_id}");
        }
    }
    Ok(())
}

/// Leave the released lease of a process that has exited.
#[cfg(test)]
pub(crate) fn record_dead_test_owner(root: &Path, scope: &str) -> Result<String> {
    let generation = Uuid::new_v4().simple().to_string();
    let path = execution_lease_path(root, scope, &generation)?;
    drop(RuntimeProcessOwnerLock::try_acquire_file(&path, true)?.context("dead owner fixture")?);
    Ok(generation)
}
