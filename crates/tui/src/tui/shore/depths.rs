use chrono::{DateTime, Utc};
use codewhale_engine::session_manager::SavedContextDepth;

use super::{App, MAX_WATER_READINGS, Reading};

const FULL: f32 = 1_000.0;

pub(crate) fn saved(app: &App, session: &str) -> Vec<SavedContextDepth> {
    if app
        .shore
        .reading_session
        .as_deref()
        .is_some_and(|owner| owner != session)
    {
        return Vec::new();
    }
    app.shore
        .readings
        .iter()
        .map(|reading| SavedContextDepth {
            at: reading.at,
            permille: (reading.depth.clamp(0.0, 1.0) * FULL).round() as u16,
        })
        .collect()
}

pub(super) fn tail(app: &App) -> Option<(usize, DateTime<Utc>)> {
    app.api_message_stamps
        .last()
        .map(|at| (app.api_message_stamps.len(), *at))
}

pub(crate) fn restore(app: &mut App, saved: &[SavedContextDepth], message_ends: &[usize]) {
    let readings = placed(saved, &app.api_message_stamps, message_ends);
    app.shore.readings = readings;
    app.shore.restored_tail = tail(app);
    app.shore
        .reading_session
        .clone_from(&app.current_session_id);
}

fn placed(
    saved: &[SavedContextDepth],
    stamps: &[DateTime<Utc>],
    message_ends: &[usize],
) -> Vec<Reading> {
    let mut saved = saved.to_vec();
    saved.sort_by_key(|depth| depth.at);
    let mut readings: Vec<Reading> = Vec::new();
    let mut start = 0;
    for (&stamp, &end) in stamps.iter().zip(message_ends) {
        let first = std::mem::replace(&mut start, end);
        if end == first {
            continue;
        }
        let known = saved.partition_point(|depth| depth.at <= stamp);
        let Some(depth) = known.checked_sub(1).map(|at| saved[at]) else {
            continue;
        };
        if readings.last().is_none_or(|last| last.at != depth.at) {
            readings.push(Reading {
                cell: first,
                at: depth.at,
                depth: f32::from(depth.permille.min(FULL as u16)) / FULL,
            });
        }
    }
    let excess = readings.len().saturating_sub(MAX_WATER_READINGS);
    readings.drain(..excess);
    readings
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(secs: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(secs, 0).unwrap()
    }

    fn depth(secs: i64, permille: u16) -> SavedContextDepth {
        SavedContextDepth {
            at: at(secs),
            permille,
        }
    }

    fn cells(readings: &[Reading]) -> Vec<(usize, u16)> {
        readings
            .iter()
            .map(|reading| (reading.cell, (reading.depth * FULL).round() as u16))
            .collect()
    }

    #[test]
    fn a_restored_branch_does_not_take_depth_from_a_later_turn() {
        let saved = [
            depth(10, 100),
            depth(20, 400),
            depth(20, 450),
            depth(40, 900),
        ];
        let stamps = [at(10), at(20), at(30), at(40)];
        let readings = placed(&saved, &stamps, &[1, 3, 4, 6]);
        assert_eq!(cells(&readings), [(0, 100), (1, 450), (4, 900)]);
        assert_eq!(
            cells(&placed(&saved, &stamps[..2], &[1, 3])),
            [(0, 100), (1, 450)]
        );
    }

    #[test]
    fn a_message_from_before_the_first_reading_stays_unknown() {
        let saved = [depth(30, 800)];
        let stamps = [at(10), at(20), at(30)];
        let readings = placed(&saved, &stamps, &[1, 2, 3]);
        assert_eq!(cells(&readings), [(2, 800)]);
        assert!(placed(&[], &stamps, &[1, 2, 3]).is_empty());
    }

    #[test]
    fn a_kept_message_after_a_checkpoint_shows_its_own_older_depth() {
        let saved = [depth(10, 900), depth(50, 200)];
        let stamps = [at(50), at(10), at(60)];
        let readings = placed(&saved, &stamps, &[1, 2, 3]);
        assert_eq!(cells(&readings), [(0, 200), (1, 900), (2, 200)]);
    }
}
