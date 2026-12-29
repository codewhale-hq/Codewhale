const DAY_MS = 86_400_000;

function noise(day, salt) {
  let hash = 2166136261;
  for (const char of `${day}|${salt}`) hash = Math.imul(hash ^ char.charCodeAt(0), 16777619);
  return ((hash >>> 0) % 10_000) / 10_000;
}

function utcDay(date) {
  return date.toISOString().slice(0, 10);
}

const CLASSES = {
  all: { ids: 2600, starts: 31_000 },
  interactive_terminal: { ids: 262, starts: 1090 },
  desktop: { ids: 9, starts: 15 },
  interactive_reach: { ids: 269, starts: 1105 },
  automation: { ids: 1900, starts: 2700 },
  service: { ids: 112, starts: 23_600 },
  ci: { ids: 26, starts: 70 },
  unstamped: { ids: 1500, starts: 2600 },
};

const INTERACTIVE = new Set(["interactive_terminal", "desktop", "interactive_reach"]);

export function legacyFixture(window, { interactiveScale = 1, source = "fixture" } = {}) {
  const daily = [];
  const from = window.dailyFrom.getTime();
  const end = window.endExclusive.getTime();
  for (let at = from; at < end; at += DAY_MS) {
    const date = new Date(at);
    const day = utcDay(date);
    const weekend = date.getUTCDay() === 0 || date.getUTCDay() === 6;
    const push = (metric, value) => daily.push({ day, metric, dim: "all", key: "all", value: Math.round(value) });
    let allStarts = 0;
    for (const [name, base] of Object.entries(CLASSES)) {
      const scale = INTERACTIVE.has(name) ? interactiveScale * (weekend ? 0.6 : 1) : name === "service" ? 1 : weekend ? 0.8 : 1;
      const ids = base.ids * scale * (0.9 + 0.2 * noise(day, name));
      const starts = base.starts * scale * (0.92 + 0.16 * noise(day, `${name}:s`));
      if (name === "all") allStarts = starts;
      push(`legacy_${name}_ids`, ids);
      push(`legacy_${name}_starts`, starts);
    }
    push("legacy_restart_loop_exits", 22_300 * (0.95 + 0.1 * noise(day, "loop")));
    push("legacy_restart_loop_ids", 5 + Math.floor(4 * noise(day, "loop-ids")));
    push("legacy_schema_3_starts", allStarts * 0.655);
    push("legacy_schema_4_starts", allStarts * 0.339);
    push("legacy_schema_1_starts", allStarts * 0.006);
    const estimated = 72_000 * (0.85 + 0.3 * noise(day, "rows"));
    const stored = estimated * (0.84 + 0.06 * noise(day, "stored"));
    push("sampling_estimated_rows", estimated);
    push("sampling_stored_rows", stored);
    push("sampling_weighted_rows", stored * (0.1 + 0.15 * noise(day, "weighted")));
  }
  const scaled = (value) => Math.round(value * interactiveScale);
  const releaseDay = utcDay(new Date(end - 12 * DAY_MS));
  const firstDay = utcDay(window.dailyFrom);
  const model = (provider, name, ok, failed) => ({ provider, model: name, stats: { turns_ok: ok, turns_failed: failed, turns: ok + failed, failure_rate: failed / (ok + failed) } });
  const tool = (name, calls, errors) => ({ tool: name, stats: { calls, errors, error_rate: errors / calls } });
  return {
    source,
    daily_from: firstDay,
    period_from: utcDay(window.periodFrom),
    through: utcDay(new Date(end - DAY_MS)),
    daily,
    windows: {
      reach_7d: scaled(1358),
      reach_7d_previous: scaled(1248),
      reach_30d: scaled(3622),
      reach_30d_previous: scaled(3391),
      terminal_7d: scaled(1332),
      terminal_30d: scaled(3492),
      desktop_7d: scaled(38),
      desktop_30d: scaled(150),
      multi_day_7d: scaled(476),
      multi_day_30d: scaled(1486),
    },
    models: [
      model("deepseek", "deepseek-v4", 41_200, 2310),
      model("anthropic", "claude-opus-5-5", 28_900, 760),
      model("openrouter", "other", 17_300, 1540),
      model("openai", "gpt-5.5", 12_100, 420),
      model("google", "gemini-3-pro", 5400, 230),
      model("moonshot", "kimi-k3", 2100, 511),
      model("openai", "other", 610, 1352),
      model("deepseek", "other", 2010, 590),
      { provider: "xai", model: "grok-5", stats: { suppressed: true } },
      { provider: "mistral", model: "mistral-large-3", stats: { suppressed: true } },
      { provider: "groq", model: "other", stats: { suppressed: true } },
    ],
    tools: [
      tool("bash", 1_240_000, 61_800),
      tool("read", 890_000, 9100),
      tool("edit", 310_000, 4400),
      tool("grep", 280_000, 2100),
      tool("write", 96_000, 1250),
      tool("execute_tools", 18_761, 2960),
      { tool: "web_fetch", stats: { suppressed: true } },
      { tool: "notebook_edit", stats: { suppressed: true } },
    ],
    versions: [
      { version: "0.10.5", ids: scaled(2710), starts: scaled(21_900) },
      { version: "0.10.4", ids: scaled(730), starts: scaled(4800) },
      { version: "0.10.2", ids: scaled(310), starts: scaled(1600) },
      { version: "0.9.12", ids: scaled(96), starts: scaled(410) },
      { version: "0.10.6", ids: { suppressed: true }, starts: { suppressed: true } },
      { version: "0.10.3", ids: { suppressed: true }, starts: { suppressed: true } },
    ],
    first_seen_from: firstDay,
    first_seen: [
      { version: "0.9.12", first_seen: firstDay },
      { version: "0.10.2", first_seen: firstDay },
      { version: "0.10.4", first_seen: firstDay },
      ...(releaseDay > firstDay ? [{ version: "0.10.5", first_seen: releaseDay }] : []),
    ],
    exits: [
      { version: "0.10.5", exit_class: "ok", exits: scaled(19_800) },
      { version: "0.10.4", exit_class: "ok", exits: scaled(4300) },
      { version: "0.10.2", exit_class: "ok", exits: scaled(1420) },
      { version: "0.10.5", exit_class: "error", exits: scaled(1310) },
      { version: "0.10.5", exit_class: "signal", exits: scaled(720) },
      { version: "0.10.4", exit_class: "error", exits: scaled(470) },
      { version: "0.10.2", exit_class: "error", exits: scaled(390) },
      { version: "0.10.5", exit_class: "panic", exits: scaled(31) },
    ],
    ingest_health: null,
    failed: [],
  };
}
