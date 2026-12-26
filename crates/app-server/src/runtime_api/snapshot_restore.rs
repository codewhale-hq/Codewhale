//! Snapshot restore helpers for the runtime HTTP API.

use std::path::Path as FsPath;

use super::{ApiError, RevertThreadFileRequest, RevertThreadFileResponse};

pub(super) fn expected_hash_is_well_formed(hash: &str) -> bool {
    hash == "absent"
        || hash.strip_prefix("sha256:").is_some_and(|digest| {
            digest.len() == 64
                && digest
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
}

pub(super) fn revert_file_from_snapshot(
    workspace: &FsPath,
    owned: &[codewhale_snapshot::WorkspaceSnapshotRef],
    req: &RevertThreadFileRequest,
) -> Result<RevertThreadFileResponse, ApiError> {
    // Every caller-supplied path passes through this one gate. It accepts a
    // workspace-relative path or an absolute path inside the workspace and
    // rejects everything else (`..`, empty, or outside the work tree). The
    // name is used literally: brackets, spaces and glob characters are part
    // of the filename, never a pattern.
    let rel =
        codewhale_snapshot::workspace_relative_path(workspace, &req.path).ok_or_else(|| {
            ApiError::bad_request(format!(
                "path must name a regular file inside the thread workspace {}; got '{}'",
                workspace.display(),
                req.path
            ))
        })?;
    if !workspace.is_dir() {
        return Err(ApiError::conflict(format!(
            "Workspace directory {} is not available; mount or restore it before restoring files.",
            workspace.display()
        )));
    }
    let repo = codewhale_snapshot::SnapshotRepo::open_or_init(workspace)
        .map_err(|e| ApiError::internal(format!("Snapshot repo unavailable: {e}")))?;
    repo.validate_restore_file(&rel)
        .map_err(map_file_restore_err)?;
    let snapshots = repo
        .list(usize::MAX)
        .map_err(|e| ApiError::internal(format!("Failed to list snapshots: {e}")))?;
    // Exact identity only: the snapshot must still exist, be a tool/pre-turn
    // restore point recorded on one of this thread's turns, and still carry
    // the session tag it was recorded with. The client may name it by the
    // commit id `GET /v1/snapshots` lists now, or by the `snapshot_id` or
    // `tree_id` its turn record holds (a prune rewrites commit ids but keeps
    // trees). A foreign, unrecorded or pruned id is a conflict the client
    // resolves by refreshing its change record.
    let restore_points: Vec<&codewhale_snapshot::WorkspaceSnapshotRef> = owned
        .iter()
        .filter(|receipt| {
            matches!(
                receipt.kind,
                codewhale_snapshot::WorkspaceSnapshotKind::Tool
                    | codewhale_snapshot::WorkspaceSnapshotKind::PreTurn
            )
        })
        .collect();
    let target = match snapshots
        .iter()
        .find(|snapshot| snapshot.id.as_str() == req.snapshot_id)
    {
        Some(listed) => restore_points
            .iter()
            .any(|receipt| receipt.matches(listed))
            .then_some(listed),
        None => restore_points
            .iter()
            .find(|receipt| {
                receipt.snapshot_id == req.snapshot_id || receipt.tree_id == req.snapshot_id
            })
            .and_then(|receipt| snapshots.iter().find(|listed| receipt.matches(listed))),
    }
    .ok_or_else(|| {
        ApiError::conflict(
            "Selected restore point is unavailable or belongs to another thread; refresh the change record and select the change again.",
        )
    })?;

    if !repo
        .path_differs_from_snapshot(&target.id, &rel)
        .map_err(map_file_restore_err)?
    {
        return Err(ApiError::conflict(format!(
            "'{}' already matches snapshot '{}'; nothing to revert.",
            rel.display(),
            target.label
        )));
    }
    let outcomes = repo
        .restore_file_if_unchanged(&target.id, &rel, &req.expected_hash)
        .map_err(map_file_restore_err)?;
    let outcome = outcomes
        .into_iter()
        .next()
        .ok_or_else(|| ApiError::conflict("Nothing was restored."))?;
    Ok(RevertThreadFileResponse {
        path: outcome.path.to_string_lossy().into_owned(),
        action: outcome.action.as_str().to_string(),
        snapshot_id: target.id.as_str().to_string(),
        snapshot_label: target.label.clone(),
    })
}

pub(super) fn map_file_restore_err(error: std::io::Error) -> ApiError {
    if error.kind() == std::io::ErrorKind::InvalidInput {
        ApiError::bad_request(error.to_string())
    } else if error.kind() == std::io::ErrorKind::WouldBlock {
        ApiError::conflict(error.to_string())
    } else {
        ApiError::internal(format!("File restore failed: {error}"))
    }
}
