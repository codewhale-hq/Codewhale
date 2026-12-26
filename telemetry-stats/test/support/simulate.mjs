import * as L from "./ledger.mjs";

const DAY_MS = 86_400_000;
const UNKNOWN_HISTORY_DAYS = 31;

export const OUTCOME_FIELDS = [
  "sessions", "sessions_with_turn", "sessions_ended_on_failure", "turns_submitted", "turns_ok", "turns_failed",
  "turns_interrupted", "auto_retries", "turns_ok_after_retry", "recovered_provider", "repeat_failure_provider",
  "unresolved_provider", "recovered_network", "repeat_failure_network", "unresolved_network", "recovered_auth",
  "repeat_failure_auth", "unresolved_auth", "recovered_other", "repeat_failure_other", "unresolved_other",
  "ttft_lt_1s", "ttft_1_3s", "ttft_3_10s", "ttft_gte_10s", "first_response_lt_30s", "first_response_30_120s",
  "first_response_2_10m", "first_response_gte_10m", "first_response_none", "tool_calls", "tool_errors",
  "tool_errors_recovered", "tool_cancelled", "code_mode_offered", "code_mode_used", "code_mode_succeeded",
];

export const MODEL_FIELDS = [
  "turns_ok", "turns_failed", "turns_interrupted", "auto_retries", "ttft_lt_1s", "ttft_1_3s", "ttft_3_10s",
  "ttft_gte_10s", "wall_lt_5s", "wall_5_30s", "wall_30_120s", "wall_gte_120s",
];

export const SHELL_FIELDS = [
  "window_ready", "first_run_view", "engine_blocked_view", "engine_blocked_recovered", "model_setup_started",
  "model_setup_done", "sign_in_ok", "sign_in_failed", "workspace_opened", "session_created", "message_sent",
  "steer_sent", "reply_ok", "reply_failed", "reply_interrupted", "reply_wait_lt_10s", "reply_wait_10_30s",
  "reply_wait_30_120s", "reply_wait_gte_120s", "retry_clicked", "retry_recovered", "settings_opened",
  "privacy_settings_opened", "model_picker_opened", "model_selected", "fleet_opened", "fleet_mission_created",
  "plugins_opened", "skills_opened", "connectors_opened", "automations_opened", "feedback_opened", "feedback_submitted",
];

const MODELS = [
  { provider: "anthropic", model: "claude-opus-5-5", weight: 26, fail: 0.8, ttft: [0.5, 0.38, 0.1, 0.02] },
  { provider: "anthropic", model: "claude-sonnet-5", weight: 20, fail: 0.8, ttft: [0.62, 0.3, 0.07, 0.01] },
  { provider: "openai", model: "gpt-5.5", weight: 16, fail: 1.0, ttft: [0.45, 0.4, 0.12, 0.03] },
  { provider: "deepseek", model: "deepseek-v4", weight: 14, fail: 1.2, ttft: [0.3, 0.42, 0.22, 0.06] },
  { provider: "openrouter", model: "other", weight: 10, fail: 1.6, ttft: [0.25, 0.4, 0.25, 0.1] },
  { provider: "google", model: "gemini-3-pro", weight: 8, fail: 1.1, ttft: [0.4, 0.4, 0.16, 0.04] },
  { provider: "moonshot", model: "kimi-k3", weight: 4, fail: 2.6, ttft: [0.2, 0.38, 0.3, 0.12] },
  { provider: "xai", model: "grok-5", weight: 2, fail: 1.3, ttft: [0.35, 0.4, 0.2, 0.05] },
];

const FEATURE_ODDS = {
  agent: [0.5, 0.45], plan: [0.6, 0.5], mcp: [0.35, 0.4], skills: [0.3, 0.3], code_mode: [0.22, 0.25],
  web_search: [0.4, 0.2], memory: [0.18, 0.2], fleet: [0.08, 0.3], workflow: [0.07, 0.15], review: [0.12, 0.12],
  hooks: [0.06, 0.6], plugins: [0.1, 0.25], automations: [0.04, 0.3],
};

const FAILURE_CLASSES = [["provider", 0.5], ["network", 0.2], ["auth", 0.2], ["other", 0.1]];
const REASONS = [["wrong_result", 0.42], ["slow", 0.2], ["confusing", 0.14], ["setup", 0.1], ["permissions", 0.08], ["other", 0.06]];

export const DEFAULTS = {
  seed: 20261220,
  end: "2026-12-19",
  days: 110,
  mode: "lossless",
  preexisting: 520,
  arrivalsPerDay: 26,
  sendFailureRate: 0.04,
  lossySendFailureRate: 0.12,
  outageRate: 0.004,
  baseVersion: "0.11.0",
  oldVersion: "0.10.9",
  releaseVersion: "0.11.1",
  releaseDaysBeforeEnd: 6,
  baseFailure: 0.05,
  releaseFailure: 0.12,
  ciPerDay: 22,
  automationDevices: 45,
  devDevices: 8,
  internalDevices: 10,
  serviceDevices: 12,
};

function mulberry32(seed) {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function dayAt(start, index) {
  return new Date(Date.parse(`${start}T00:00:00Z`) + index * DAY_MS).toISOString().slice(0, 10);
}

function bump(map, key, by = 1) {
  map.set(key, (map.get(key) ?? 0) + by);
}

export class Truth {
  constructor(days) {
    this.days = days;
    this.dayIndex = new Map(days.map((day, index) => [day, index]));
    this.active = new Map();
    this.history = new Map();
    this.preexisting = new Set();
    this.created = new Map();
    this.stages = new Map();
    this.stageDetail = new Map();
    this.features = new Map();
    this.generated = new Map();
    this.delivered = new Map();
    this.expired = 0;
  }

  mark(track, device, day) {
    let days = this.active.get(track);
    if (!days) this.active.set(track, (days = new Map()));
    let set = days.get(day);
    if (!set) days.set(day, (set = new Set()));
    if (set.has(device)) return;
    set.add(device);
    let devices = this.history.get(track);
    if (!devices) this.history.set(track, (devices = new Map()));
    const list = devices.get(device);
    if (list) list.push(this.dayIndex.get(day));
    else devices.set(device, [this.dayIndex.get(day)]);
  }

  daily(track, day) {
    return this.active.get(track)?.get(day)?.size ?? 0;
  }

  window(track, endDay, windowDays) {
    const end = this.dayIndex.get(endDay);
    const seen = new Set();
    for (let index = Math.max(0, end - windowDays + 1); index <= end; index += 1) {
      for (const device of this.active.get(track)?.get(this.days[index]) ?? []) seen.add(device);
    }
    return seen.size;
  }

  inCohort(device, firstIndex) {
    return !this.preexisting.has(device) || firstIndex - this.created.get(device) > UNKNOWN_HISTORY_DAYS;
  }

  newOn(track, day) {
    const index = this.dayIndex.get(day);
    let total = 0;
    for (const [device, list] of this.history.get(track) ?? []) if (list[0] === index && this.inCohort(device, index)) total += 1;
    return total;
  }

  retention(track, cohortDay, n) {
    const index = this.dayIndex.get(cohortDay);
    let cohort = 0;
    let returned = 0;
    for (const [device, list] of this.history.get(track) ?? []) {
      if (list[0] !== index || !this.inCohort(device, index)) continue;
      cohort += 1;
      if (list.includes(index + n)) returned += 1;
    }
    return { cohort, returned };
  }

  upgradingStarted(track, day, n = 0) {
    const index = this.dayIndex.get(day);
    let total = 0;
    for (const [device, list] of this.history.get(track) ?? []) {
      if (list[0] === index && !this.inCohort(device, index) && list.includes(index + n)) total += 1;
    }
    return total;
  }

  lateTracksOnExistingDevices(track) {
    let total = 0;
    for (const [device, list] of this.history.get(track) ?? []) if (this.preexisting.has(device) && this.inCohort(device, list[0])) total += 1;
    return total;
  }

  firstWeekReturn(track, cohortDay) {
    const index = this.dayIndex.get(cohortDay);
    let cohort = 0;
    let returned = 0;
    for (const [device, list] of this.history.get(track) ?? []) {
      if (list[0] !== index || !this.inCohort(device, index)) continue;
      cohort += 1;
      if (list.length > 1 && list[1] - index <= 7) returned += 1;
    }
    return { cohort, returned };
  }

  stage(runClass, stage, from, to) {
    let total = 0;
    for (const day of this.days) if (day >= from && day <= to) total += this.stages.get(`${day}|${runClass}|${stage}`) ?? 0;
    return total;
  }

  feature(runClass, feature, stage, from, to) {
    let total = 0;
    for (const day of this.days) if (day >= from && day <= to) total += this.features.get(`${day}|${runClass}|${feature}|${stage}`) ?? 0;
    return total;
  }

  sum(which, family, runClass, counter, from, to) {
    let total = 0;
    for (const day of this.days) if (day >= from && day <= to) total += this[which].get(`${day}|${family}|${runClass}|${counter}`) ?? 0;
    return total;
  }
}

const WINDOW_EVENTS = new Set(["activation", "shell_usage", "feedback_response", "provider_picker_usage"]);

export function factKey(event) {
  switch (event.event) {
    case "activity_day":
      return `activity|${event.scope}|${event.level}|${event.run_class}|${event.days_ago}`;
    case "activation":
      return `activation|${event.stage}|${event.run_class}`;
    case "feature_day":
      return `feature|${event.run_class}|${event.days_ago}`;
    case "model_outcome":
      return `model|${event.provider}|${event.model}`;
    case "feedback_response":
      return null;
    default:
      return event.event;
  }
}

export function pack(events) {
  const batches = [];
  let open = null;
  let keys = new Set();
  let answers = 0;
  for (const event of events) {
    const key = factKey(event);
    const answer = event.event === "feedback_response";
    if (open === null || open.length === 32 || (answer && answers === 4) || (key !== null && keys.has(key))) {
      batches.push((open = []));
      keys = new Set();
      answers = 0;
    }
    open.push(event);
    if (key !== null) keys.add(key);
    if (answer) answers += 1;
  }
  return batches;
}

export function simulate(options = {}, sink = { accept(_batch, _day) {} }) {
  const config = { ...DEFAULTS, ...options };
  const rand = mulberry32(config.seed);
  const chance = (p) => rand() < p;
  const int = (low, high) => low + Math.floor(rand() * (high - low + 1));
  const poisson = (lambda) => {
    const limit = Math.exp(-lambda);
    let k = 0;
    let p = 1;
    do {
      k += 1;
      p *= rand();
    } while (p > limit);
    return k - 1;
  };
  const weighted = (pairs) => {
    const total = pairs.reduce((sum, pair) => sum + pair[1], 0);
    let roll = rand() * total;
    for (const pair of pairs) {
      roll -= pair[1];
      if (roll <= 0) return pair[0];
    }
    return pairs[pairs.length - 1][0];
  };
  const bucket = (ids, odds) => weighted(ids.map((id, index) => [id, odds[index]]));
  const uuid = () => {
    const hex = Array.from({ length: 32 }, () => Math.floor(rand() * 16).toString(16));
    hex[12] = "4";
    hex[16] = "89ab"[Math.floor(rand() * 4)];
    const text = hex.join("");
    return `${text.slice(0, 8)}-${text.slice(8, 12)}-${text.slice(12, 16)}-${text.slice(16, 20)}-${text.slice(20)}`;
  };

  const start = dayAt(config.end, 1 - config.days);
  const days = Array.from({ length: config.days }, (_, index) => dayAt(start, index));
  const truth = new Truth(days);
  const releaseIndex = config.days - 1 - config.releaseDaysBeforeEnd;
  const lossless = config.mode === "lossless";
  const devices = [];
  let nextId = 0;
  let batches = 0;
  let sendsFailed = 0;
  let sendsOk = 0;

  const weekdayFactor = (index) => {
    const weekday = new Date(`${days[index]}T00:00:00Z`).getUTCDay();
    return weekday === 0 || weekday === 6 ? 0.55 : 1;
  };

  function makeDevice(index, runClass, { preexisting = false, surfaces, version, activity } = {}) {
    const model = weighted(MODELS.map((entry) => [entry, entry.weight]));
    const device = {
      id: nextId += 1,
      ledger: null,
      preexisting,
      desktopFrom: null,
      runClass,
      surfaces: surfaces ?? weighted([[["tui"], 62], [["desktop"], 20], [["tui", "desktop"], 14], [["web-app"], 4]]),
      os: weighted([["macos", 55], ["linux", 30], ["windows", 15]]),
      version: version ?? (index >= releaseIndex ? config.releaseVersion : chance(0.18) ? config.oldVersion : config.baseVersion),
      arrival: index,
      alive: true,
      pActive: activity ?? weighted([[0.82, 22], [0.45, 38], [0.16, 40]]),
      model,
      features: Object.fromEntries(Object.entries(FEATURE_ODDS).filter(([, [adopt]]) => chance(adopt)).map(([feature, [, daily]]) => [feature, daily])),
      modelReady: preexisting,
      firstOk: preexisting,
      failedBefore: 0,
      stagesDone: new Set(),
      lastFeature: new Map(),
      launchSec: null,
      retry: {},
      lastFailed: {},
      offlineUntil: -1,
    };
    if (preexisting) truth.preexisting.add(device.id);
    if (preexisting && runClass === "interactive" && device.surfaces.length === 2 && chance(0.5)) device.desktopFrom = int(34, 48);
    devices.push(device);
    return device;
  }

  for (let i = 0; i < config.preexisting; i += 1) makeDevice(0, "interactive", { preexisting: true, version: chance(0.25) ? config.oldVersion : config.baseVersion });
  for (let i = 0; i < config.automationDevices; i += 1) makeDevice(0, "automation", { preexisting: chance(0.5), surfaces: ["exec"], activity: 0.8, version: config.baseVersion });
  for (let i = 0; i < config.devDevices; i += 1) makeDevice(0, "dev", { preexisting: true, surfaces: ["tui"], activity: 0.6, version: "0.11.2-dev.3" });
  for (let i = 0; i < config.internalDevices; i += 1) makeDevice(0, "internal", { preexisting: true, surfaces: chance(0.5) ? ["tui"] : ["desktop"], activity: 0.7, version: config.baseVersion });
  for (let i = 0; i < config.serviceDevices; i += 1) makeDevice(0, "service", { preexisting: true, surfaces: [i % 3 === 0 ? "mcp-server" : "serve"], activity: 0.9, version: i < 2 ? config.oldVersion : config.baseVersion });

  function stage(device, surface, name, index, nowSec) {
    const day = days[index];
    L.markStage(device.ledger, { surface, runClass: device.runClass, stage: name, nowSec, day });
    if (truth.preexisting.has(device.id) || device.stagesDone.has(name)) return;
    if (name !== "first_launch" && !device.stagesDone.has("first_launch")) return;
    device.stagesDone.add(name);
    bump(truth.stages, `${day}|${device.runClass}|${name}`);
    bump(truth.stageDetail, `${day}|${surface}|${device.runClass}|${name}`);
  }

  function useFeature(device, surface, feature, index) {
    const day = days[index];
    L.markFeature(device.ledger, { surface, runClass: device.runClass, feature, day });
    const last = device.lastFeature.get(feature);
    if (last === index) return;
    const unknown = truth.preexisting.has(device.id) && index - truth.created.get(device.id) <= UNKNOWN_HISTORY_DAYS;
    const kind = last === undefined ? (unknown ? "returning" : "first") : index - last <= 28 ? "repeat" : "returning";
    device.lastFeature.set(feature, index);
    bump(truth.features, `${day}|${device.runClass}|${feature}|${kind}`);
  }

  function failureRate(device) {
    const base = device.version.startsWith(config.releaseVersion) ? config.releaseFailure : config.baseFailure;
    return Math.min(0.6, base * device.model.fail * (device.runClass === "automation" || device.runClass === "ci" ? 1.4 : 1));
  }

  function session(device, surface, index, launchOnly) {
    const day = days[index];
    const runClass = device.runClass;
    if (device.ledger === null) {
      device.ledger = L.newLedger({ preexisting: device.preexisting, created: day });
      truth.created.set(device.id, index);
    }
    const ledger = device.ledger;
    const nowSec = Math.floor(Date.parse(`${day}T00:00:00Z`) / 1000) + int(6 * 3600, 20 * 3600);
    const interactive = runClass === "interactive";
    const app = interactive && (surface === "desktop" || surface === "web-app");
    const firstDay = index === device.arrival && !truth.preexisting.has(device.id);

    L.markActive(ledger, { surface, level: "launch", runClass, day });
    truth.mark(`home|launch|${runClass}`, device.id, day);
    truth.mark(`${surface}|launch|${runClass}`, device.id, day);
    if (device.launchSec === null) device.launchSec = nowSec;
    stage(device, surface, "first_launch", index, device.launchSec);

    const outcome = Object.fromEntries(OUTCOME_FIELDS.map((field) => [field, 0]));
    const model = Object.fromEntries(MODEL_FIELDS.map((field) => [field, 0]));
    const shell = app ? Object.fromEntries(SHELL_FIELDS.map((field) => [field, 0])) : null;
    outcome.sessions = 1;
    let picker = null;
    const ask = (prompt, answer, reason) => {
      L.queueFeedback(ledger, { surface, day, prompt, answer, reason });
      bump(truth.generated, `feedback|${prompt}|${answer}`);
    };

    if (shell) {
      shell.window_ready = 1;
      if (firstDay) {
        shell.first_run_view = 1;
        shell.model_setup_started = 1;
      }
      if (chance(0.07)) {
        shell.engine_blocked_view = 1;
        if (chance(0.55)) shell.engine_blocked_recovered = 1;
      }
      if (chance(0.3)) shell[chance(0.92) ? "sign_in_ok" : "sign_in_failed"] = 1;
      for (const [view, odds] of [["settings_opened", 0.12], ["privacy_settings_opened", 0.03], ["model_picker_opened", 0.2], ["fleet_opened", 0.06], ["plugins_opened", 0.05], ["skills_opened", 0.07], ["connectors_opened", 0.04], ["automations_opened", 0.03], ["feedback_opened", 0.02]]) {
        if (chance(odds)) shell[view] = 1;
      }
      if (shell.model_picker_opened && chance(0.6)) shell.model_selected = 1;
      if (shell.fleet_opened && chance(0.3)) shell.fleet_mission_created = 1;
      if (shell.feedback_opened && chance(0.5)) shell.feedback_submitted = 1;
    }

    if (!device.modelReady && chance(firstDay ? 0.86 : 0.4)) {
      device.modelReady = true;
      stage(device, surface, "model_ready", index, nowSec + int(20, 900));
      if (shell) shell.model_setup_done = 1;
    }
    const blocked = shell !== null && shell.engine_blocked_view === 1 && shell.engine_blocked_recovered === 0;
    const engage = !launchOnly && device.modelReady && !blocked && chance(runClass === "service" ? 0.15 : firstDay ? 0.78 : device.firstOk ? 0.94 : 0.5);

    if (interactive && surface !== "exec" && (firstDay || chance(0.05))) {
      const opens = int(1, 3);
      picker = { opens, selections: int(0, opens) };
    }

    if (engage) {
      L.markActive(ledger, { surface, level: "engaged", runClass, day });
      truth.mark(`home|engaged|${runClass}`, device.id, day);
      truth.mark(`${surface}|engaged|${runClass}`, device.id, day);
      stage(device, surface, "first_turn_submitted", index, nowSec + int(30, 1800));
      if (shell) {
        shell.workspace_opened = 1;
        shell.session_created = 1;
      }
      const turns = runClass === "interactive" || runClass === "internal" ? 1 + poisson(5) : int(1, 3);
      const pFail = failureRate(device);
      let previousFailure = null;
      let anyOk = false;
      outcome.sessions_with_turn = 1;
      for (let turn = 0; turn < turns; turn += 1) {
        outcome.turns_submitted += 1;
        if (shell) shell.message_sent += 1;
        const retries = chance(0.07) ? int(1, 2) : 0;
        outcome.auto_retries += retries;
        model.auto_retries += retries;
        const roll = rand();
        const result = roll < pFail ? "failed" : roll < pFail + 0.04 ? "interrupted" : "ok";
        if (previousFailure !== null) {
          outcome[`${result === "ok" ? "recovered" : result === "failed" ? "repeat_failure" : "unresolved"}_${previousFailure}`] += 1;
          if (shell && chance(0.5)) {
            shell.retry_clicked += 1;
            if (result === "ok") shell.retry_recovered += 1;
          }
          if (result === "ok" && interactive && chance(0.12)) {
            const answer = weighted([["yes", 50], ["no", 16], ["skip", 10], ["ignored", 22], ["never_ask", 2]]);
            ask("did_that_fix_it", answer, answer === "no" && chance(0.8) ? weighted(REASONS) : null);
          }
        }
        previousFailure = null;
        if (result === "failed") {
          outcome.turns_failed += 1;
          model.turns_failed += 1;
          previousFailure = weighted(FAILURE_CLASSES);
          if (shell) shell.reply_failed += 1;
          if (!device.firstOk) {
            L.noteFailedTurn(ledger, { runClass });
            device.failedBefore += 1;
          }
        } else {
          const ttft = bucket(["ttft_lt_1s", "ttft_1_3s", "ttft_3_10s", "ttft_gte_10s"], device.model.ttft);
          outcome[ttft] += 1;
          model[ttft] += 1;
          model[bucket(["wall_lt_5s", "wall_5_30s", "wall_30_120s", "wall_gte_120s"], [0.18, 0.47, 0.27, 0.08])] += 1;
          if (shell) shell[bucket(["reply_wait_lt_10s", "reply_wait_10_30s", "reply_wait_30_120s", "reply_wait_gte_120s"], [0.55, 0.28, 0.13, 0.04])] += 1;
          if (result === "interrupted") {
            outcome.turns_interrupted += 1;
            model.turns_interrupted += 1;
            if (shell) shell.reply_interrupted += 1;
          } else {
            outcome.turns_ok += 1;
            model.turns_ok += 1;
            if (retries > 0) outcome.turns_ok_after_retry += 1;
            if (shell) shell.reply_ok += 1;
            anyOk = true;
            if (!device.firstOk) {
              device.firstOk = true;
              stage(device, surface, "first_turn_ok", index, nowSec + int(60, 3600));
            }
          }
        }
        const calls = poisson(runClass === "interactive" ? 7 : 4);
        outcome.tool_calls += calls;
        for (let call = 0; call < calls; call += 1) {
          if (chance(0.045)) {
            outcome.tool_errors += 1;
            if (chance(0.6)) outcome.tool_errors_recovered += 1;
          } else if (chance(0.01)) outcome.tool_cancelled += 1;
        }
        if (shell && chance(0.05)) shell.steer_sent += 1;
      }
      if (previousFailure !== null) {
        outcome[`unresolved_${previousFailure}`] += 1;
        outcome.sessions_ended_on_failure = 1;
      }
      outcome[anyOk ? bucket(["first_response_lt_30s", "first_response_30_120s", "first_response_2_10m", "first_response_gte_10m"], [0.42, 0.36, 0.17, 0.05]) : "first_response_none"] += 1;
      if (chance(0.9)) {
        outcome.code_mode_offered = 1;
        if ("code_mode" in device.features && chance(device.features.code_mode * 2)) {
          outcome.code_mode_used = 1;
          useFeature(device, surface, "code_mode", index);
          if (chance(0.84)) outcome.code_mode_succeeded = 1;
        }
      }
      for (const [feature, odds] of Object.entries(device.features)) {
        if (feature !== "code_mode" && chance(odds)) useFeature(device, surface, feature, index);
      }
      if (interactive && chance(0.02)) {
        const answer = weighted([["yes", 44], ["no", 12], ["skip", 12], ["ignored", 30], ["never_ask", 2]]);
        ask("was_this_helpful", answer, answer === "no" && chance(0.75) ? weighted(REASONS) : null);
      }
    } else {
      outcome.first_response_none = 1;
      if (firstDay && interactive && chance(0.35)) {
        const answer = weighted([["no", 40], ["skip", 20], ["ignored", 38], ["never_ask", 2]]);
        ask("setup_blocker", answer, answer === "no" ? weighted([["setup", 50], ["confusing", 25], ["permissions", 15], ["other", 10]]) : null);
      }
    }
    if (runClass === "service" && device.id % 6 === 0) ledger.health.restart_loop_suppressed += poisson(120);
    if (chance(0.004)) ledger.health.events_dropped += 1;

    const sums = [{ event: "outcome_usage", run_class: runClass, counters: outcome }];
    if (MODEL_FIELDS.some((field) => model[field] > 0)) sums.push({ event: "model_outcome", provider: device.model.provider, model: device.model.model, counters: model });
    if (picker) sums.push({ event: "provider_picker_usage", counters: picker });
    if (shell) sums.push({ event: "shell_usage", counters: shell });
    for (const [field, value] of Object.entries(outcome)) bump(truth.generated, `${day}|outcome|${runClass}|${field}`, value);

    send(device, surface, index, sums);
  }

  function send(device, surface, index, sums) {
    const day = days[index];
    const ledger = device.ledger;
    const before = ledger.health.reports_expired;
    const { events, taken } = L.takePending(ledger, { surface, today: day });
    truth.expired += ledger.health.reports_expired - before;
    const health = L.takeHealth(ledger);
    const all = [...sums, ...(health ? [health] : []), ...events];
    const windowed = surface === "desktop" || surface === "web-app";
    const packed = windowed
      ? [...pack(all.filter((event) => WINDOW_EVENTS.has(event.event))), ...pack(all.filter((event) => !WINDOW_EVENTS.has(event.event)))]
      : pack(all);
    let ok;
    const tail = lossless && index >= config.days - 6;
    if (lossless) ok = device.lastFailed[surface] === true || !chance(config.sendFailureRate);
    else {
      if (index >= device.offlineUntil && chance(config.outageRate)) device.offlineUntil = index + int(9, 20);
      ok = index >= device.offlineUntil && !chance(config.lossySendFailureRate);
    }
    if (!ok) {
      sendsFailed += 1;
      L.failed(ledger);
      if (tail) {
        device.lastFailed[surface] = true;
        send(device, surface, index, []);
        return;
      }
      device.lastFailed[surface] = true;
      if (lossless && device.retry[surface] === undefined) device.retry[surface] = index + int(1, 5);
      return;
    }
    sendsOk += 1;
    device.lastFailed[surface] = false;
    delete device.retry[surface];
    for (const batchEvents of packed) {
      batches += 1;
      sink.accept(
        {
          schema_version: 7,
          notice_version: 9,
          sent_at: `${day}T${String(int(0, 23)).padStart(2, "0")}:${String(int(0, 59)).padStart(2, "0")}:${String(int(0, 59)).padStart(2, "0")}Z`,
          install_id: uuid(),
          app_version: device.version,
          git_sha: null,
          surface,
          os: device.os,
          arch: "other",
          libc: "none",
          tty: false,
          events: batchEvents,
        },
        day,
      );
    }
    L.acknowledge(ledger, taken);
    if (health) L.clearHealth(ledger, health);
    for (const event of sums) {
      if (event.event === "outcome_usage") for (const [field, value] of Object.entries(event.counters)) bump(truth.delivered, `${day}|outcome|${event.run_class}|${field}`, value);
      if (event.event === "model_outcome") for (const [field, value] of Object.entries(event.counters)) bump(truth.delivered, `${day}|model|${event.provider}/${event.model}|${field}`, value);
      if (event.event === "shell_usage") for (const [field, value] of Object.entries(event.counters)) bump(truth.delivered, `${day}|shell|${surface}|${field}`, value);
      if (event.event === "provider_picker_usage") for (const [field, value] of Object.entries(event.counters)) bump(truth.delivered, `${day}|picker|${surface}|${field}`, value);
    }
    for (const event of events) if (event.event === "feedback_response") bump(truth.delivered, `feedback|${event.prompt}|${event.answer}`);
  }

  for (let index = 0; index < config.days; index += 1) {
    const factor = weekdayFactor(index);
    const arrivals = poisson(config.arrivalsPerDay * (0.6 + 0.4 * factor));
    for (let i = 0; i < arrivals; i += 1) makeDevice(index, "interactive");
    const runs = poisson(config.ciPerDay * factor);
    for (let i = 0; i < runs; i += 1) {
      const runner = makeDevice(index, "ci", { surfaces: ["exec"], activity: 0, version: chance(0.5) ? "0.11.2-ci.1" : config.baseVersion });
      runner.modelReady = true;
      if (lossless) runner.lastFailed.exec = true;
      session(runner, "exec", index, chance(0.1));
      runner.alive = false;
    }
    for (const device of devices) {
      if (device.runClass === "ci" || device.arrival > index) continue;
      if (index >= releaseIndex && device.version === config.baseVersion && device.runClass === "interactive" && chance(0.45)) device.version = config.releaseVersion;
      const today = new Map();
      const first = device.arrival === index && !truth.preexisting.has(device.id);
      if (first) today.set(device.surfaces[0], false);
      else if (device.alive && chance(device.pActive * (device.runClass === "interactive" ? factor : 0.7 + 0.3 * factor))) {
        if (device.surfaces.length === 1) today.set(device.surfaces[0], false);
        else {
          const desktop = device.desktopFrom === null || index >= device.desktopFrom;
          if (chance(0.75) || !desktop) today.set("tui", false);
          if (desktop && (chance(0.6) || today.size === 0)) today.set("desktop", false);
        }
      }
      for (const [surface, due] of Object.entries(device.retry)) if (due <= index && !today.has(surface)) today.set(surface, true);
      for (const [surface, launchOnly] of today) session(device, surface, index, launchOnly);
      if (device.alive && device.runClass === "interactive" && !truth.preexisting.has(device.id) && index > device.arrival) {
        if (chance(index - device.arrival <= 7 ? 0.06 : 0.008)) device.alive = false;
      } else if (first && !device.firstOk && chance(0.45)) device.alive = false;
      else if (device.alive && truth.preexisting.has(device.id) && device.runClass === "interactive" && chance(0.004)) device.alive = false;
    }
  }

  return {
    truth,
    config,
    start,
    days,
    release: { version: config.releaseVersion, previous: config.baseVersion, day: days[releaseIndex] },
    stats: { devices: devices.length, batches, sends_ok: sendsOk, sends_failed: sendsFailed, facts_expired: truth.expired },
  };
}
