const DAY_MS = 86_400_000;
const REPORTS = "reports";
const OTHER = "other";

export const OUTCOME_OS_COUNTERS = ["sessions", "sessions_with_turn", "sessions_ended_on_failure", "turns_submitted", "turns_ok", "turns_failed", "turns_interrupted", "tool_calls", "tool_errors"];
export const SHELL_OS_COUNTERS = ["window_ready", "first_run_view", "engine_blocked_view", "engine_blocked_recovered", "model_setup_started", "model_setup_done", "message_sent", "reply_ok", "reply_failed"];

function shiftDay(day, delta) {
  return new Date(Date.parse(`${day}T00:00:00Z`) + delta * DAY_MS).toISOString().slice(0, 10);
}

export function reduceVersion(appVersion) {
  const match = /^(\d+\.\d+\.\d+)(.*)$/.exec(String(appVersion));
  if (!match) throw new Error(`app_version ${appVersion} is not a release version`);
  return match[2] === "" ? match[1] : `${match[1]}-pre`;
}

function closed(value, allowed) {
  return !allowed || allowed.has(value) ? value : OTHER;
}

export function tallyBatch(batch, receiptDay, { releasedLines = null, providers = null, models = null } = {}) {
  if (batch.schema_version !== 7) throw new Error("only schema 7 batches are tallied");
  const rows = [];
  const add = (day, metric, k1, k2, k3, k4, value) => {
    if (value > 0) rows.push({ day, metric, k1: String(k1), k2: String(k2), k3: String(k3), k4: String(k4), value });
  };
  const reduced = reduceVersion(batch.app_version);
  const version = !releasedLines || releasedLines.has(reduced.split(".").slice(0, 2).join(".")) ? reduced : OTHER;
  const surface = batch.surface;
  for (const event of batch.events) {
    const dated = typeof event.days_ago === "number" ? shiftDay(receiptDay, -event.days_ago) : receiptDay;
    switch (event.event) {
      case "activity_day": {
        const scope = event.scope === "home" ? "home" : surface;
        add(dated, "activity_gap", scope, event.run_class, event.level, event.gap_days === null ? "new" : event.gap_days, 1);
        add(dated, "activity_age", scope, event.run_class, event.level, event.age_days, 1);
        if (event.gap_days !== null && event.gap_days === event.age_days && event.age_days <= 30) {
          add(dated, "activity_first_return", scope, event.run_class, event.level, event.age_days, 1);
        }
        if (event.scope === "home") {
          add(dated, "activity_version", version, event.run_class, event.level, "", 1);
          add(dated, "activity_os", batch.os, event.run_class, event.level, "", 1);
        }
        break;
      }
      case "activation":
        add(dated, "activation", surface, event.run_class, event.stage, event.elapsed, 1);
        if (event.stage === "first_turn_ok") add(dated, "activation_failed_before", surface, event.run_class, "first_turn_ok", event.failed_before, 1);
        break;
      case "feature_day":
        for (const [feature, stage] of Object.entries(event.features)) add(dated, "feature", surface, event.run_class, feature, stage, 1);
        break;
      case "outcome_usage":
        for (const [name, value] of Object.entries(event.counters)) {
          add(receiptDay, "outcome", surface, event.run_class, version, name, value);
          if (OUTCOME_OS_COUNTERS.includes(name)) add(receiptDay, "outcome_os", batch.os, event.run_class, "", name, value);
        }
        add(receiptDay, "outcome", surface, event.run_class, version, REPORTS, 1);
        add(receiptDay, "outcome_os", batch.os, event.run_class, "", REPORTS, 1);
        break;
      case "model_outcome":
        for (const [name, value] of Object.entries(event.counters)) add(receiptDay, "model", closed(event.provider, providers), closed(event.model, models), version, name, value);
        add(receiptDay, "model", closed(event.provider, providers), closed(event.model, models), version, REPORTS, 1);
        break;
      case "provider_picker_usage":
        add(receiptDay, "picker", surface, "", "", "opens", event.counters.opens);
        add(receiptDay, "picker", surface, "", "", "selections", event.counters.selections);
        add(receiptDay, "picker", surface, "", "", "batches", 1);
        break;
      case "shell_usage":
        for (const [name, value] of Object.entries(event.counters)) {
          add(receiptDay, "shell", surface, "", version, name, value);
          if (SHELL_OS_COUNTERS.includes(name)) add(receiptDay, "shell_os", surface, batch.os, "", name, value);
        }
        add(receiptDay, "shell", surface, "", version, REPORTS, 1);
        add(receiptDay, "shell_os", surface, batch.os, "", REPORTS, 1);
        break;
      case "feedback_response":
        add(receiptDay, "feedback", surface, event.prompt, event.answer, event.reason ?? "none", 1);
        break;
      case "client_health":
        for (const [name, value] of Object.entries(event.counters)) add(receiptDay, "health", surface, "", version, name, value);
        add(receiptDay, "health", surface, "", version, REPORTS, 1);
        break;
      default:
        throw new Error(`unknown schema 7 event ${event.event}`);
    }
  }
  add(receiptDay, "ingest", "7", "", "", "batches", 1);
  add(receiptDay, "ingest", "7", "", "", "events", batch.events.length);
  return rows;
}

export function createMemorySink(options = {}) {
  const totals = new Map();
  let batches = 0;
  return {
    accept(batch, receiptDay) {
      batches += 1;
      for (const row of tallyBatch(batch, receiptDay, options)) {
        const id = [row.day, row.metric, row.k1, row.k2, row.k3, row.k4].join("\u0000");
        const existing = totals.get(id);
        if (existing) existing.value += row.value;
        else totals.set(id, { ...row });
      }
    },
    rows() {
      return [...totals.values()];
    },
    get batches() {
      return batches;
    },
  };
}

export const UPSERT = "INSERT INTO exact_daily (day, metric, k1, k2, k3, k4, value) VALUES (?, ?, ?, ?, ?, ?, ?) ON CONFLICT (day, metric, k1, k2, k3, k4) DO UPDATE SET value = value + excluded.value";

export function createSqliteSink(database, options = {}) {
  const statement = database.prepare(UPSERT);
  return {
    accept(batch, receiptDay) {
      for (const row of tallyBatch(batch, receiptDay, options)) statement.run(row.day, row.metric, row.k1, row.k2, row.k3, row.k4, row.value);
    },
  };
}

export function writeRows(database, rows) {
  const statement = database.prepare(UPSERT);
  database.exec("BEGIN");
  for (const row of rows) statement.run(row.day, row.metric, row.k1, row.k2, row.k3, row.k4, row.value);
  database.exec("COMMIT");
}
