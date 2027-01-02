use std::collections::HashSet;
use std::io;
use std::time::Duration;

use super::{Snapshot, SnapshotId, SnapshotRepo, is_turn_boundary_label, run_git};
use crate::size::forget_store_size;

const RECLAIM_PENDING_FILE: &str = "codewhale-reclaim-pending";
const RECLAIM_FAILED_FILE: &str = "codewhale-reclaim-failed";
const RECLAIM_RETRY_AFTER: Duration = Duration::from_secs(15 * 60);
const PENDING_PRUNE_VERSION: &str = "v1";
const PENDING_PRUNE_ANCHOR_PREFIX: &str = "anchor ";

pub(super) struct PendingPrune {
    pub(super) anchor: String,
    pub(super) pruned: HashSet<String>,
}

impl PendingPrune {
    fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
        if lines.next()? != PENDING_PRUNE_VERSION {
            return None;
        }
        let anchor = lines.next()?.strip_prefix(PENDING_PRUNE_ANCHOR_PREFIX)?;
        if !SnapshotId::is_well_formed(anchor) {
            return None;
        }
        let mut pruned = HashSet::new();
        for line in lines {
            if !SnapshotId::is_well_formed(line) {
                return None;
            }
            pruned.insert(line.to_string());
        }
        if pruned.is_empty() {
            return None;
        }
        Some(Self {
            anchor: anchor.to_string(),
            pruned,
        })
    }

    fn encode(&self) -> String {
        let mut ids: Vec<&str> = self.pruned.iter().map(String::as_str).collect();
        ids.sort_unstable();
        let mut out = String::with_capacity(
            PENDING_PRUNE_VERSION.len()
                + 1
                + PENDING_PRUNE_ANCHOR_PREFIX.len()
                + self.anchor.len()
                + 1
                + ids.len() * 41,
        );
        out.push_str(PENDING_PRUNE_VERSION);
        out.push('\n');
        out.push_str(PENDING_PRUNE_ANCHOR_PREFIX);
        out.push_str(&self.anchor);
        out.push('\n');
        for id in ids {
            out.push_str(id);
            out.push('\n');
        }
        out
    }

    pub(super) fn filter_live(&self, snapshots: &mut Vec<Snapshot>) -> bool {
        let Some(anchor_idx) = snapshots
            .iter()
            .position(|snapshot| snapshot.id.as_str() == self.anchor)
        else {
            return false;
        };
        let mut index = 0usize;
        snapshots.retain(|snapshot| {
            let keep = index <= anchor_idx || !self.pruned.contains(snapshot.id.as_str());
            index += 1;
            keep
        });
        true
    }
}

pub(super) fn select_count_prune_survivors(
    snapshots: &[Snapshot],
    max_count: usize,
) -> (Vec<Snapshot>, Vec<Snapshot>) {
    let mut boundaries_kept = 0usize;
    let mut survivors = Vec::new();
    let mut dropped = Vec::new();
    for (index, snapshot) in snapshots.iter().enumerate() {
        let boundary = is_turn_boundary_label(&snapshot.label);
        let keep = index < max_count || (boundary && boundaries_kept < max_count);
        if keep {
            if boundary {
                boundaries_kept += 1;
            }
            survivors.push(snapshot.clone());
        } else {
            dropped.push(snapshot.clone());
        }
    }
    (survivors, dropped)
}

impl SnapshotRepo {
    /// Expire the reflog and gc every unreachable object now, reclaiming the
    /// space of the snapshots a prune dropped. Runs only under the snapshot
    /// write lock: an immediate prune is safe because no other writer that
    /// takes the lock can hold a new, not yet referenced object meanwhile.
    pub(super) fn reclaim_unreachable(&self) {
        let reclaimed = [
            &["reflog", "expire", "--expire=now", "--all"][..],
            &["gc", "--prune=now", "--quiet"],
        ]
        .into_iter()
        .all(|args| {
            run_git(&self.git_dir, &self.work_tree, args)
                .is_ok_and(|output| output.status.success())
        });
        forget_store_size(&self.git_dir);
        if reclaimed {
            let _ = std::fs::remove_file(self.git_dir.join(RECLAIM_PENDING_FILE));
            let _ = std::fs::remove_file(self.git_dir.join(RECLAIM_FAILED_FILE));
        } else {
            self.record_reclaim_failure();
            let _ = self.mark_reclaim_pending();
        }
    }

    fn record_reclaim_failure(&self) {
        let _ = std::fs::write(self.git_dir.join(RECLAIM_FAILED_FILE), b"");
    }

    fn mark_reclaim_pending(&self) -> io::Result<()> {
        codewhale_util::utils::write_atomic(&self.git_dir.join(RECLAIM_PENDING_FILE), b"")
    }

    pub(super) fn pending_prune(&self) -> Option<PendingPrune> {
        let text = std::fs::read_to_string(self.git_dir.join(RECLAIM_PENDING_FILE)).ok()?;
        PendingPrune::parse(&text)
    }

    fn write_pending_prune(&self, pending: &PendingPrune) -> io::Result<()> {
        codewhale_util::utils::write_atomic(
            &self.git_dir.join(RECLAIM_PENDING_FILE),
            pending.encode().as_bytes(),
        )
    }

    pub(super) fn clear_pending_prune_payload(&self) {
        if self.pending_prune().is_some() {
            let _ = self.mark_reclaim_pending();
        }
    }

    pub(super) fn defer_reclaim(&self) {
        if let Err(err) = self.mark_reclaim_pending() {
            tracing::debug!(target: "snapshot", "could not defer snapshot gc, running it now: {err}");
            self.reclaim_unreachable();
        }
    }

    fn defer_prune(
        &self,
        raw_snapshots: &[Snapshot],
        survivors: &[Snapshot],
        dropped: &[Snapshot],
    ) -> io::Result<()> {
        let mut pruned: HashSet<String> = dropped
            .iter()
            .map(|snapshot| snapshot.id.as_str().to_string())
            .collect();
        if let Some(existing) = self.pending_prune()
            && raw_snapshots
                .iter()
                .any(|snapshot| snapshot.id.as_str() == existing.anchor)
        {
            pruned.extend(existing.pruned);
        }
        let pending = PendingPrune {
            anchor: raw_snapshots[0].id.as_str().to_string(),
            pruned,
        };
        if let Err(err) = self.write_pending_prune(&pending) {
            tracing::debug!(
                target: "snapshot",
                "could not defer snapshot survivor-chain rebuild, running it now: {err}"
            );
            self.rebuild_survivor_chain(survivors, &raw_snapshots[0].id)?;
            self.defer_reclaim();
        }
        Ok(())
    }

    pub(super) fn apply_pending_prune_locked(&self) -> io::Result<bool> {
        let Some(pending) = self.pending_prune() else {
            return Ok(false);
        };
        let raw_snapshots = self.list_raw(usize::MAX)?;
        if raw_snapshots.is_empty() {
            self.clear_pending_prune_payload();
            return Ok(false);
        }
        let mut survivors = raw_snapshots.clone();
        if !pending.filter_live(&mut survivors)
            || survivors.len() == raw_snapshots.len()
            || survivors.is_empty()
        {
            self.clear_pending_prune_payload();
            return Ok(false);
        }
        self.rebuild_survivor_chain(&survivors, &raw_snapshots[0].id)?;
        Ok(true)
    }

    pub(super) fn flush_pending_reclaim_locked(&self) -> bool {
        let head_moved = match self.apply_pending_prune_locked() {
            Ok(moved) => moved,
            Err(err) => {
                tracing::debug!(
                    target: "snapshot",
                    "pending survivor-chain rebuild failed under size pressure: {err}"
                );
                self.record_reclaim_failure();
                return false;
            }
        };
        self.reclaim_unreachable();
        head_moved
    }

    pub(super) fn reclaim_is_pending(&self) -> bool {
        self.git_dir.join(RECLAIM_PENDING_FILE).exists()
    }

    fn reclaim_failed_recently(&self) -> bool {
        std::fs::metadata(self.git_dir.join(RECLAIM_FAILED_FILE))
            .and_then(|failed| failed.modified())
            .is_ok_and(|at| at.elapsed().is_ok_and(|age| age < RECLAIM_RETRY_AFTER))
    }

    pub fn reclaim_pending(&self) -> io::Result<bool> {
        if !self.reclaim_is_pending() || self.reclaim_failed_recently() {
            return Ok(false);
        }
        self.with_write_lock(|| {
            if !self.reclaim_is_pending() || self.reclaim_failed_recently() {
                return Ok(false);
            }
            if let Err(err) = self.apply_pending_prune_locked() {
                self.record_reclaim_failure();
                return Err(err);
            }
            self.reclaim_unreachable();
            Ok(true)
        })
    }

    /// `Self::prune_keep_last_n` for the prune that follows every snapshot:
    /// it waits until half a window of snapshots is due to go, journals those
    /// dropped commits so they disappear from listings immediately, and leaves
    /// both the survivor-chain rebuild and gc for [`Self::reclaim_pending`].
    /// The store then holds at most half a window more live snapshots than
    /// `Self::prune_keep_last_n` would keep.
    pub fn prune_keep_last_n_batched(&self, max_count: usize) -> io::Result<usize> {
        self.with_write_lock(|| {
            let min_removed = (max_count / 2).max(1);
            let pending = self.pending_prune();
            let raw_snapshots = self.list_raw(usize::MAX)?;
            if raw_snapshots.is_empty() {
                return Ok(0);
            }
            let mut live = raw_snapshots.clone();
            if let Some(pending) = &pending {
                pending.filter_live(&mut live);
            }
            if live.len() <= max_count {
                return Ok(0);
            }
            let (survivors, dropped) = select_count_prune_survivors(&live, max_count);
            if dropped.len() < min_removed || survivors.is_empty() {
                return Ok(0);
            }
            self.defer_prune(&raw_snapshots, &survivors, &dropped)?;
            Ok(dropped.len())
        })
    }
}
