use crate::tui::history::ToolRun;

pub(super) const ACTIVE_REVISION_DOMAIN: u64 = 1 << 63;

pub(super) fn tool_run_summary_revision(
    run: &ToolRun,
    revisions: &[u64],
    history_len: usize,
    active_revisions: &[u64],
    active_rev: u64,
) -> u64 {
    members_summary_revision(
        0xA11C_EA5E_D00D_2692u64 ^ ((run.start as u64) << 32) ^ (run.count as u64),
        run.start..run.start.saturating_add(run.count),
        0,
        revisions,
        history_len,
        active_revisions,
        active_rev,
    )
}

pub(super) fn members_summary_revision(
    seed: u64,
    members: impl Iterator<Item = usize>,
    salt: u64,
    revisions: &[u64],
    history_len: usize,
    active_revisions: &[u64],
    active_rev: u64,
) -> u64 {
    let mut revision = seed ^ salt.rotate_left(17);
    let mut extends_into_active = false;
    for idx in members {
        extends_into_active |= idx >= history_len;
        let cell_revision = revisions
            .get(idx)
            .copied()
            .map(history_entry_revision)
            .unwrap_or_else(|| {
                let active_idx = idx.saturating_sub(history_len);
                let entry_rev = active_revisions
                    .get(active_idx)
                    .copied()
                    .unwrap_or(active_rev);
                active_entry_revision(entry_rev, (active_idx as u64).wrapping_add(1))
            });
        revision = revision.rotate_left(7) ^ cell_revision;
    }
    revision_in_domain(revision, extends_into_active)
}

pub(super) fn revision_in_domain(revision: u64, active: bool) -> u64 {
    let payload = revision & !ACTIVE_REVISION_DOMAIN;
    if active {
        ACTIVE_REVISION_DOMAIN | payload
    } else {
        payload
    }
}

pub(super) fn history_entry_revision(revision: u64) -> u64 {
    revision_in_domain(revision, false)
}

pub(crate) fn active_entry_revision(active_rev: u64, salt: u64) -> u64 {
    let mixed = active_rev
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(salt);
    revision_in_domain(mixed, true)
}
