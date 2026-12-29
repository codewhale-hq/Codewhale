const DAY_MS = 86_400_000;

export function dayNumber(day: string): number {
  const ms = Date.parse(`${day}T00:00:00Z`);
  if (!/^\d{4}-\d\d-\d\d$/.test(day) || Number.isNaN(ms)) throw new RangeError(`invalid day ${day}`);
  return Math.round(ms / DAY_MS);
}

export function dayFromNumber(number: number): string {
  return new Date(number * DAY_MS).toISOString().slice(0, 10);
}

export function addDays(day: string, delta: number): string {
  return dayFromNumber(dayNumber(day) + delta);
}

export function dayRange(from: string, to: string): string[] {
  const out: string[] = [];
  for (let n = dayNumber(from); n <= dayNumber(to); n += 1) out.push(dayFromNumber(n));
  return out;
}

export function weekday(day: string): number {
  return (((dayNumber(day) + 3) % 7) + 7) % 7;
}

export function weekStart(day: string): string {
  return addDays(day, -weekday(day));
}

export function lastCompleteWeek(through: string): { from: string; to: string } {
  const to = weekday(through) === 6 ? through : addDays(weekStart(through), -1);
  return { from: addDays(to, -6), to };
}
