import { addDays, dayNumber, dayRange } from "./days";
import type { ExactIndex } from "./exact-index";
import type { ExactRow, Track } from "./types";

export const MAX_WINDOW_DAYS = 31;
export const HEADLINE_TRACK: Track = { scope: "home", runClass: "interactive", level: "engaged" };
export const LAUNCH_TRACK: Track = { scope: "home", runClass: "interactive", level: "launch" };

function onTrack(track: Track): (row: ExactRow) => boolean {
  return (row) => row.k1 === track.scope && row.k2 === track.runClass && row.k3 === track.level;
}

export function dailyActives(index: ExactIndex, track: Track, day: string): number {
  return index.sumOn("activity_gap", day, onTrack(track));
}

export function dailyNew(index: ExactIndex, track: Track, day: string): number {
  const match = onTrack(track);
  return index.sumOn("activity_gap", day, (row) => match(row) && row.k4 === "new");
}

export function dailyReturning(index: ExactIndex, track: Track, day: string): number {
  return dailyActives(index, track, day) - dailyNew(index, track, day);
}

export function windowActives(index: ExactIndex, track: Track, endDay: string, windowDays: number): number {
  if (!Number.isInteger(windowDays) || windowDays < 1 || windowDays > MAX_WINDOW_DAYS) {
    throw new RangeError(`window must be 1..${MAX_WINDOW_DAYS} days`);
  }
  const match = onTrack(track);
  const start = dayNumber(endDay) - windowDays + 1;
  let total = 0;
  for (let offset = 0; offset < windowDays; offset += 1) {
    const day = addDays(endDay, offset - windowDays + 1);
    for (const row of index.on("activity_gap", day)) {
      if (!match(row)) continue;
      if (row.k4 === "new" || Number(row.k4) > dayNumber(day) - start) total += row.value;
    }
  }
  return total;
}

export function windowNew(index: ExactIndex, track: Track, endDay: string, windowDays: number): number {
  const match = onTrack(track);
  return index.sum("activity_gap", addDays(endDay, 1 - windowDays), endDay, (row) => match(row) && row.k4 === "new");
}

export interface ActivityDay {
  day: string;
  active: number;
  new: number;
  returning: number;
  active_7d: number;
  active_28d: number;
  active_30d: number;
}

export function activitySeries(index: ExactIndex, track: Track, from: string, to: string): ActivityDay[] {
  return dayRange(from, to).map((day) => {
    const active = dailyActives(index, track, day);
    const fresh = dailyNew(index, track, day);
    return {
      day,
      active,
      new: fresh,
      returning: active - fresh,
      active_7d: windowActives(index, track, day, 7),
      active_28d: windowActives(index, track, day, 28),
      active_30d: windowActives(index, track, day, 30),
    };
  });
}

export function deviceDays(index: ExactIndex, track: Track, from: string, to: string): number {
  return index.sum("activity_gap", from, to, onTrack(track));
}

export function stickiness(index: ExactIndex, track: Track, endDay: string, windowDays = 28): { mean_daily: number; window: number; ratio: number | null } {
  const window = windowActives(index, track, endDay, windowDays);
  const mean = deviceDays(index, track, addDays(endDay, 1 - windowDays), endDay) / windowDays;
  return { mean_daily: mean, window, ratio: window > 0 ? mean / window : null };
}

export function tracksSeen(index: ExactIndex, from: string, to: string, level: string, runClass: string): string[] {
  const scopes = new Set<string>();
  for (const row of index.between("activity_gap", from, to)) {
    if (row.k2 === runClass && row.k3 === level && row.k1 !== "home") scopes.add(row.k1);
  }
  return [...scopes].sort();
}
