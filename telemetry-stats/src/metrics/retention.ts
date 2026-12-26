import { addDays, dayNumber, dayRange, weekStart } from "./days";
import type { ExactIndex } from "./exact-index";
import { cell } from "./suppress";
import type { Cell, ExactRow, Track } from "./types";

export const MAX_RETENTION_DAY = 30;

function onTrack(track: Track): (row: ExactRow) => boolean {
  return (row) => row.k1 === track.scope && row.k2 === track.runClass && row.k3 === track.level;
}

export function cohortSize(index: ExactIndex, track: Track, cohortDay: string): number {
  const match = onTrack(track);
  return index.sumOn("activity_age", cohortDay, (row) => match(row) && row.k4 === "0");
}

export function returnedOnDay(index: ExactIndex, track: Track, cohortDay: string, n: number): number {
  if (!Number.isInteger(n) || n < 0 || n > MAX_RETENTION_DAY) throw new RangeError(`retention day must be 0..${MAX_RETENTION_DAY}`);
  const match = onTrack(track);
  return index.sumOn("activity_age", addDays(cohortDay, n), (row) => match(row) && row.k4 === String(n));
}

export interface RetentionPoint {
  n: number;
  cohort: number;
  returned: number;
  rate: number | null;
  cohort_days: number;
}

export function cohortCurve(index: ExactIndex, track: Track, cohortDay: string, through: string): RetentionPoint[] {
  return pooledRetention(index, track, cohortDay, cohortDay, through);
}

export function pooledRetention(index: ExactIndex, track: Track, firstCohort: string, lastCohort: string, through: string): RetentionPoint[] {
  const cohorts = dayRange(firstCohort, lastCohort).map((day) => ({ day, size: cohortSize(index, track, day) }));
  const out: RetentionPoint[] = [];
  for (let n = 0; n <= MAX_RETENTION_DAY; n += 1) {
    let cohort = 0;
    let returned = 0;
    let cohortDays = 0;
    for (const { day, size } of cohorts) {
      if (dayNumber(day) + n > dayNumber(through)) continue;
      cohortDays += 1;
      cohort += size;
      returned += returnedOnDay(index, track, day, n);
    }
    out.push({ n, cohort, returned, rate: cohort > 0 ? returned / cohort : null, cohort_days: cohortDays });
  }
  return out;
}

export function firstWeekReturn(index: ExactIndex, track: Track, firstCohort: string, lastCohort: string, through: string): { cohort: number; returned: number; rate: number | null; cohort_days: number } {
  const match = onTrack(track);
  let cohort = 0;
  let returned = 0;
  let cohortDays = 0;
  for (const day of dayRange(firstCohort, lastCohort)) {
    if (dayNumber(day) + 7 > dayNumber(through)) continue;
    cohortDays += 1;
    cohort += cohortSize(index, track, day);
    for (let n = 1; n <= 7; n += 1) {
      returned += index.sumOn("activity_first_return", addDays(day, n), (row) => match(row) && row.k4 === String(n));
    }
  }
  return { cohort, returned, rate: cohort > 0 ? returned / cohort : null, cohort_days: cohortDays };
}

export const COHORT_TABLE_DAYS = [1, 3, 7, 14, 21, 28, 30] as const;

export interface CohortWeek {
  week: string;
  cohort: number;
  cells: { n: number; rate: Cell<number> | null; returned: Cell<number> | null }[];
}

export function cohortWeeks(index: ExactIndex, track: Track, from: string, through: string): CohortWeek[] {
  const out: CohortWeek[] = [];
  for (let start = weekStart(from); start <= through; start = addDays(start, 7)) {
    const end = addDays(start, 6);
    const lastCohortDay = end <= through ? end : through;
    const days = dayRange(start, lastCohortDay);
    const size = days.reduce((total, day) => total + cohortSize(index, track, day), 0);
    const cells = COHORT_TABLE_DAYS.map((n) => {
      if (dayNumber(end) + n > dayNumber(through)) return { n, rate: null, returned: null };
      const returned = days.reduce((total, day) => total + returnedOnDay(index, track, day, n), 0);
      return { n, rate: size > 0 ? cell(size, returned / size) : null, returned: cell(size, returned) };
    });
    out.push({ week: start, cohort: size, cells });
  }
  return out;
}
