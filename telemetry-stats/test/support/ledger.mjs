const DAY_MS = 86_400_000;
const CAP = 31;
const KEEP_DAYS = 7;
const REPEAT_DAYS = 28;

export const RUN_CLASSES = ["interactive", "automation", "service", "ci", "dev", "internal"];
export const LEVELS = ["launch", "engaged"];
export const STAGES = ["first_launch", "model_ready", "first_turn_submitted", "first_turn_ok"];
export const FEATURES = [
  "agent", "fleet", "workflow", "mcp", "skills", "code_mode", "web_search",
  "memory", "automations", "plan", "review", "hooks", "plugins",
];
export const HEALTH_FIELDS = [
  "flush_ok", "flush_failed", "events_dropped", "spools_recovered",
  "spools_expired", "reports_expired", "restart_loop_suppressed",
];

export function dayNumber(day) {
  return Math.round(Date.parse(`${day}T00:00:00Z`) / DAY_MS);
}

export function newLedger({ preexisting = false, created = null } = {}) {
  return {
    version: 1,
    preexisting,
    created,
    tracks: {},
    features: {},
    activation: {},
    pending: [],
    health: Object.fromEntries(HEALTH_FIELDS.map((field) => [field, 0])),
  };
}

function unknownHistory(ledger, day) {
  if (!ledger.preexisting) return false;
  if (ledger.created === null) ledger.created = day;
  return dayNumber(day) - dayNumber(ledger.created) <= CAP;
}

function markTrack(ledger, key, day, fact) {
  const track = ledger.tracks[key];
  const today = dayNumber(day);
  if (track && today <= dayNumber(track.last)) return false;
  const pre = track ? track.pre === true : unknownHistory(ledger, day);
  const gap = track ? Math.min(CAP, today - dayNumber(track.last)) : pre ? CAP : null;
  const age = pre ? CAP : track ? Math.min(CAP, today - dayNumber(track.first)) : 0;
  ledger.tracks[key] = pre ? { first: track ? track.first : day, last: day, pre: true } : { first: track ? track.first : day, last: day };
  ledger.pending.push({ day, surface: fact.scope === "home" ? null : fact.surface, event: { event: "activity_day", scope: fact.scope, level: fact.level, run_class: fact.run_class, gap_days: gap, age_days: age } });
  return true;
}

export function markActive(ledger, { surface, level, runClass, day }) {
  const home = markTrack(ledger, `home|${level}|${runClass}`, day, { scope: "home", level, run_class: runClass });
  const own = markTrack(ledger, `${surface}|${level}|${runClass}`, day, { scope: "surface", surface, level, run_class: runClass });
  return home || own;
}

export function markFeature(ledger, { surface, runClass, feature, day }) {
  if (!FEATURES.includes(feature)) throw new Error(`unknown feature ${feature}`);
  const key = `${runClass}|${feature}`;
  const last = ledger.features[key];
  const today = dayNumber(day);
  if (last && today <= dayNumber(last)) return false;
  const stage = last
    ? today - dayNumber(last) <= REPEAT_DAYS ? "repeat" : "returning"
    : unknownHistory(ledger, day) ? "returning" : "first";
  ledger.features[key] = day;
  ledger.pending.push({ day, surface, feature: { run_class: runClass, feature, stage } });
  return true;
}

function elapsedBucket(seconds) {
  if (seconds < 300) return "lt_5m";
  if (seconds < 3600) return "5_60m";
  if (seconds < 86_400) return "1_24h";
  if (seconds < 604_800) return "1_7d";
  return "gte_7d";
}

function failedBucket(count) {
  return count === 0 ? "0" : count <= 2 ? "1_2" : "3_plus";
}

export function noteFailedTurn(ledger, { runClass }) {
  const state = ledger.activation[runClass];
  if (!state || state.done.includes("first_turn_ok")) return;
  state.failed_before += 1;
}

export function markStage(ledger, { surface, runClass, stage, nowSec, day }) {
  if (!STAGES.includes(stage)) throw new Error(`unknown stage ${stage}`);
  if (ledger.preexisting) return false;
  let state = ledger.activation[runClass];
  if (!state) {
    if (stage !== "first_launch") return false;
    state = ledger.activation[runClass] = { first_launch_at: nowSec, failed_before: 0, done: [] };
  }
  if (state.done.includes(stage)) return false;
  state.done.push(stage);
  ledger.pending.push({
    day,
    surface,
    event: {
      event: "activation",
      stage,
      run_class: runClass,
      elapsed: stage === "first_launch" ? "lt_5m" : elapsedBucket(Math.max(0, nowSec - state.first_launch_at)),
      failed_before: stage === "first_turn_ok" ? failedBucket(state.failed_before) : "0",
    },
  });
  return true;
}

export function queueFeedback(ledger, { surface, day, prompt, answer, reason = null }) {
  ledger.pending.push({ day, surface, undated: true, event: { event: "feedback_response", prompt, answer, reason: answer === "no" ? reason : null } });
}

export function expire(ledger, today) {
  const now = dayNumber(today);
  const kept = ledger.pending.filter((fact) => now - dayNumber(fact.day) <= KEEP_DAYS);
  ledger.health.reports_expired += ledger.pending.length - kept.length;
  ledger.pending = kept;
}

export function takePending(ledger, { surface, today }) {
  expire(ledger, today);
  const now = dayNumber(today);
  const taken = [];
  const events = [];
  const featureDays = new Map();
  for (const fact of ledger.pending) {
    if (fact.surface !== null && fact.surface !== surface) continue;
    const daysAgo = Math.max(0, now - dayNumber(fact.day));
    taken.push(fact);
    if (fact.event) {
      events.push(fact.undated ? { ...fact.event } : { ...fact.event, days_ago: daysAgo });
      continue;
    }
    const key = `${fact.day}|${fact.feature.run_class}`;
    let event = featureDays.get(key);
    if (!event) {
      event = { event: "feature_day", run_class: fact.feature.run_class, days_ago: daysAgo, features: {} };
      featureDays.set(key, event);
      events.push(event);
    }
    event.features[fact.feature.feature] = fact.feature.stage;
  }
  return { events, taken };
}

export function acknowledge(ledger, taken) {
  const done = new Set(taken);
  ledger.pending = ledger.pending.filter((fact) => !done.has(fact));
  ledger.health.flush_ok += 1;
}

export function failed(ledger) {
  ledger.health.flush_failed += 1;
}

export function takeHealth(ledger) {
  const counters = { ...ledger.health };
  return Object.values(counters).some((value) => value > 0) ? { event: "client_health", counters } : null;
}

export function clearHealth(ledger, sent) {
  for (const field of HEALTH_FIELDS) ledger.health[field] = Math.max(0, ledger.health[field] - (sent.counters[field] ?? 0));
}
