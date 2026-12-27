/**
 * The doc and the validator are welded.
 *
 * `docs/TELEMETRY.md` is a promise to users, and the Rust suite already welds it
 * to the client's structs. This file welds it to the *server*: the field names
 * and enum spellings are parsed back out of the markdown and compared for set
 * equality against `src/schema.ts`. A field published in the doc that this
 * endpoint would reject fails here; a field this endpoint would accept that the
 * doc never published fails here too. Neither can be fixed by editing only one
 * side.
 *
 * The parsers below mirror `crates/telemetry/src/tests.rs` on purpose — same
 * fenced-block extraction, same "identifier followed by a colon is a key" rule.
 */

import { describe, expect, it } from "vitest";

import { HEALTH_OUTCOMES, HEALTH_REJECT_CLASSES, UNKNOWN_SCHEMA } from "../src/health";
import {
  ANSWERS,
  ARCHES,
  BATCH_MAX_BYTES,
  BATCH_MAX_EVENTS,
  COLD_START_BUCKETS,
  COUNTER_FIELDS,
  DURATION_BUCKETS,
  ELAPSED,
  ENVELOPE_FIELDS,
  ERROR_FIELDS,
  EVENT_FIELDS,
  EVENT_NAMES,
  EXIT_CLASSES,
  FAILED_BEFORE,
  FEATURES,
  FEATURE_STAGES,
  HEALTH_COUNTER_FIELDS,
  INSTALL_KINDS,
  LEVELS,
  LIBCS,
  LOCAL_EVENT_FIELDS,
  LOCAL_MAX_COUNTER,
  LOCAL_EVENT_NAMES,
  LOCAL_MAX_EVENTS,
  LOCAL_MAX_VERSION_MAJOR,
  LOCAL_MAX_VERSION_MINOR,
  LOCAL_MAX_VERSION_PATCH,
  LOCAL_MIN_EVENTS,
  LOCAL_NOTICE_VERSION,
  LOCAL_SCHEMA_VERSION,
  LOCAL_SINGLETON_EVENTS,
  LOCAL_SURFACES,
  MAX_AGE_DAYS,
  MAX_BODY_BYTES,
  MAX_DAYS_AGO,
  MAX_FEEDBACK_RESPONSES,
  MAX_GAP_DAYS,
  MAX_MODEL_OUTCOMES,
  MAX_PICKER_OPENS,
  MODEL_OUTCOME_COUNTER_FIELDS,
  OSES,
  OUTCOME_COUNTER_FIELDS,
  OUTCOME_OS_COUNTER_FIELDS,
  PICKER_COUNTER_FIELDS,
  PICKER_SURFACES,
  PRODUCT_COUNTER_FIELDS,
  PROMPTS,
  OPERATIONS_FIELDS,
  REASONS,
  RUN_CLASSES,
  SCHEMA_VERSION,
  SCOPES,
  SESSION_SOURCES,
  SHELL_COUNTER_FIELDS,
  SHELL_OS_COUNTER_FIELDS,
  SHELL_SURFACES,
  STAGES,
  SURFACES,
  TURN_WALL_FIELDS,
  validateBatch,
} from "../src/schema";
import { MAX_FIRST_RETURN_DAYS, REPORTS_KEY, TALLY_METRICS } from "../src/tally";
import { DOC, goldenBatch } from "./support";

/** Every fenced ```jsonc block, in document order. */
function jsoncBlocks(doc: string): string[] {
  const blocks: string[] = [];
  let current: string[] | null = null;
  for (const raw of doc.split("\n")) {
    const line = raw.trimEnd();
    if (current === null) {
      if (line.trim() === "```jsonc") current = [];
      continue;
    }
    if (line.trim() === "```") {
      blocks.push(current.join("\n"));
      current = null;
    } else {
      current.push(line);
    }
  }
  return blocks;
}

/**
 * Every `"name":` key in a block, nested objects included. Values are never
 * matched: a key is an identifier-shaped string followed by a colon, and no
 * value in these blocks has that shape.
 */
function documentedKeys(block: string): Set<string> {
  const keys = new Set<string>();
  const pattern = /"([a-z0-9_]+)"\s*:/g;
  for (const match of block.matchAll(pattern)) {
    keys.add(match[1]);
  }
  return keys;
}

/** The rows of the first markdown table after `anchor`, as `[first, rest]`. */
function tableAfter(doc: string, anchor: string): Array<[string, string]> {
  const lines = doc.split("\n");
  const start = lines.findIndex((line) => line.includes(anchor));
  expect(start, `anchor not found in docs/TELEMETRY.md: ${anchor}`).toBeGreaterThanOrEqual(0);

  const rows: Array<[string, string]> = [];
  let inTable = false;
  for (const line of lines.slice(start + 1)) {
    const trimmed = line.trim();
    if (!trimmed.startsWith("|")) {
      if (inTable) break;
      continue;
    }
    inTable = true;
    // Split on pipes that are not escaped as `\|` — escaped pipes are enum
    // separators inside a cell, not cell boundaries.
    const cells = trimmed
      .replace(/^\|/, "")
      .replace(/\|$/, "")
      .split(/(?<!\\)\|/)
      .map((cell) => cell.trim());
    const first = (cells[0] ?? "").replace(/`/g, "").trim();
    if (first === "" || /^[-:]+$/.test(first)) continue;
    if (first.toLowerCase() === "field" || first.toLowerCase() === "file") continue;
    rows.push([first, cells.slice(1).join(" | ")]);
  }
  return rows;
}

/**
 * The enum list a table row publishes: the first backticked run in the row's
 * remaining cells that contains a `\|` separator.
 */
function enumFromRow(rows: Array<[string, string]>, field: string): string[] {
  const row = rows.find(([name]) => name === field);
  expect(row, `no table row for ${field}`).toBeDefined();
  const rest = (row as [string, string])[1].replace(/\\\|/g, "|");
  for (const match of rest.matchAll(/`([^`]+)`/g)) {
    if (match[1].includes("|")) {
      return match[1].split("|").map((value) => value.trim());
    }
  }
  throw new Error(`no enum list published for ${field}`);
}

/** Every token the doc puts inside backticks, split on `|` and `,`. */
function documentedTokens(doc: string): Set<string> {
  const tokens = new Set<string>();
  const unescaped = doc.replace(/\\\|/g, "|");
  for (const match of unescaped.matchAll(/`([^`\n]+)`/g)) {
    for (const part of match[1].split(/[|,]/)) {
      tokens.add(part.trim());
    }
  }
  return tokens;
}

const BLOCKS = jsoncBlocks(DOC);
const TOKENS = documentedTokens(DOC);

describe("the doc and the validator publish the same fields", () => {
  it("finds one jsonc block for each envelope and one per event", () => {
    expect(BLOCKS).toHaveLength(
      1 + EVENT_NAMES.filter((name) => name !== "funnel_usage").length + 1 + LOCAL_EVENT_NAMES.length,
    );
  });

  it("agrees on the envelope field set", () => {
    expect([...documentedKeys(BLOCKS[0])].sort()).toEqual(
      [...ENVELOPE_FIELDS].sort(),
    );
  });

  it("agrees on the install_or_upgrade field set", () => {
    expect([...documentedKeys(BLOCKS[1])].sort()).toEqual(
      [...EVENT_FIELDS.install_or_upgrade].sort(),
    );
  });

  it("agrees on the session_start field set", () => {
    expect([...documentedKeys(BLOCKS[2])].sort()).toEqual(
      [...EVENT_FIELDS.session_start].sort(),
    );
  });

  it("agrees on the session_end field set, nested objects included", () => {
    const expected = [
      ...EVENT_FIELDS.session_end,
      ...COUNTER_FIELDS,
      ...ERROR_FIELDS,
      ...TURN_WALL_FIELDS,
    ].sort();
    expect([...documentedKeys(BLOCKS[3])].sort()).toEqual(expected);
  });

  it("agrees on the panic field set", () => {
    expect([...documentedKeys(BLOCKS[4])].sort()).toEqual(
      [...EVENT_FIELDS.panic].sort(),
    );
  });

  it("agrees on aggregate product and operations fields", () => {
    expect([...documentedKeys(BLOCKS[5])].sort()).toEqual(
      [...EVENT_FIELDS.product_usage, ...PRODUCT_COUNTER_FIELDS].sort(),
    );
    expect([...documentedKeys(BLOCKS[6])].sort()).toEqual(
      ["event", ...OPERATIONS_FIELDS].sort(),
    );
  });

  it("agrees on the counters table, field for field", () => {
    const rows = tableAfter(DOC, "**`counters`** — closed field set");
    expect(rows.map(([name]) => name)).toEqual([...COUNTER_FIELDS]);
  });

  it("agrees on the errors table, field for field", () => {
    const rows = tableAfter(DOC, "**`errors`** — closed field set");
    expect(rows.map(([name]) => name)).toEqual([...ERROR_FIELDS]);
  });

  it("agrees on the envelope table, field for field", () => {
    const rows = tableAfter(DOC, "### Batch envelope");
    expect(rows.map(([name]) => name)).toEqual([...ENVELOPE_FIELDS]);
  });
});

describe("the doc and the validator publish the same enums", () => {
  const rows = tableAfter(DOC, "### Batch envelope");

  it.each([
    ["surface", SURFACES],
    ["os", OSES],
    ["arch", ARCHES],
    ["libc", LIBCS],
  ] as const)("agrees on the %s whitelist", (field, expected) => {
    expect(enumFromRow(rows, field).sort()).toEqual([...expected].sort());
  });

  it.each([
    ["install kind", INSTALL_KINDS],
    ["session source", SESSION_SOURCES],
    ["duration bucket", DURATION_BUCKETS],
    ["exit class", EXIT_CLASSES],
    ["cold start bucket", COLD_START_BUCKETS],
  ] as const)("publishes every %s value it accepts", (_label, values) => {
    for (const value of values) {
      expect(TOKENS.has(value), `${value} is not in docs/TELEMETRY.md`).toBe(
        true,
      );
    }
  });
});

describe("the doc and the validator publish the same limits", () => {
  it("agrees on SCHEMA_VERSION", () => {
    const match = DOC.match(/`SCHEMA_VERSION\s*=\s*(\d+)`/);
    expect(match).not.toBeNull();
    expect(Number((match as RegExpMatchArray)[1])).toBe(SCHEMA_VERSION);
    expect(goldenBatch().schema_version).toBe(1); // preserved legacy golden
  });

  it("agrees on the per-batch caps", () => {
    const match = DOC.match(/Capped at (\d+) events or (\d+) KiB per batch/);
    expect(match).not.toBeNull();
    const [, events, kib] = match as RegExpMatchArray;
    expect(Number(events)).toBe(BATCH_MAX_EVENTS);
    expect(Number(kib) * 1024).toBe(BATCH_MAX_BYTES);
  });

  it("caps the body above what a conforming client can send", () => {
    // 65536 event bytes + 199 commas + ~375 bytes of envelope keys and values.
    const worstCaseBody = BATCH_MAX_BYTES + (BATCH_MAX_EVENTS - 1) + 375;
    expect(MAX_BODY_BYTES).toBeGreaterThan(worstCaseBody);
    // …and not so far above it that the cap has stopped meaning anything.
    expect(MAX_BODY_BYTES).toBeLessThan(worstCaseBody * 2);
  });

  it("agrees that the disk rings are larger than one batch", () => {
    const caps = DOC.match(/ring capped at (\d+) records \(the header counts as one\) or\s+(\d+) KiB/);
    expect(caps).not.toBeNull();
    const [, records, kib] = caps as RegExpMatchArray;
    expect(Number(records)).toBe(512);
    expect(Number(kib)).toBe(256);
    expect(MAX_BODY_BYTES).toBeLessThan(Number(kib) * 1024);
  });
});

describe("the red line the doc publishes", () => {
  it("still says batches are IP-stripped at ingest", () => {
    // If this line ever leaves the doc, the deploy of this Worker needs a
    // second look before it ships.
    expect(DOC).toContain("Batches are **IP-stripped at ingest**");
    expect(DOC).toContain(
      "No IP is stored, logged, or joined to `install_id`",
    );
  });
});

describe("the doc and the validator publish the same schema 7 local aggregates", () => {
  const SECTION = DOC.split("## Local aggregates in the source candidate (schema 7)")[1]
    ?.split("## Website funnel aggregates in the source candidate")[0] ?? "";
  const LOCAL_BLOCKS = jsoncBlocks(SECTION);
  const blockFor = (name: string): string => {
    const found = LOCAL_BLOCKS.filter((text) => text.includes(`"event": "${name}"`));
    expect(found, `one jsonc block for ${name}`).toHaveLength(1);
    return found[0];
  };
  const example = (name: string): Record<string, unknown> => JSON.parse(blockFor(name));
  const rows = tableAfter(SECTION, "### Shared values");

  it("has its own section between the red-line list and the website funnel", () => {
    expect(SECTION.length).toBeGreaterThan(0);
    expect(DOC).not.toContain("Provider picker counts in the collector source");
    expect(LOCAL_BLOCKS).toHaveLength(1 + LOCAL_EVENT_NAMES.length);
  });

  it("agrees on the envelope field set and its fixed values", () => {
    const envelope = LOCAL_BLOCKS[0];
    expect([...documentedKeys(envelope)].sort()).toEqual([...ENVELOPE_FIELDS].sort());
    expect(envelope).toMatch(new RegExp(`"schema_version":\\s*${LOCAL_SCHEMA_VERSION},`));
    expect(envelope).toMatch(new RegExp(`"notice_version":\\s*${LOCAL_NOTICE_VERSION},`));
    expect(envelope).toMatch(/"git_sha":\s*null,/);
    expect(envelope).toMatch(/"arch":\s*"other",/);
    expect(envelope).toMatch(/"libc":\s*"none",/);
    expect(envelope).toMatch(/"tty":\s*false,/);
  });

  it.each([
    ["activity_day", []],
    ["activation", []],
    ["outcome_usage", OUTCOME_COUNTER_FIELDS],
    ["model_outcome", MODEL_OUTCOME_COUNTER_FIELDS],
    ["provider_picker_usage", PICKER_COUNTER_FIELDS],
    ["shell_usage", SHELL_COUNTER_FIELDS],
    ["feedback_response", []],
    ["client_health", HEALTH_COUNTER_FIELDS],
  ] as Array<[string, readonly string[]]>)("agrees on the %s field set, counters included", (name, counters) => {
    expect([...documentedKeys(blockFor(name))].sort()).toEqual(
      [...LOCAL_EVENT_FIELDS[name], ...counters].sort(),
    );
  });

  it("agrees on the feature_day field set and publishes only real features in its example", () => {
    const keys = [...documentedKeys(blockFor("feature_day"))];
    const features = keys.filter((key) => !LOCAL_EVENT_FIELDS.feature_day.includes(key));
    expect(keys.filter((key) => LOCAL_EVENT_FIELDS.feature_day.includes(key)).sort()).toEqual(
      [...LOCAL_EVENT_FIELDS.feature_day].sort(),
    );
    expect(features.length).toBeGreaterThan(0);
    for (const feature of features) expect(FEATURES).toContain(feature);
  });

  it("publishes examples the validator accepts as one batch", () => {
    const envelope = JSON.parse(LOCAL_BLOCKS[0].replace("[ … ]", "[]"));
    const events = LOCAL_EVENT_NAMES.map(example);
    expect(validateBatch({ ...envelope, events })).toEqual({ ok: true, batch: { ...envelope, events } });
  });

  it.each([
    ["surface", LOCAL_SURFACES],
    ["run_class", RUN_CLASSES],
    ["scope", SCOPES],
    ["level", LEVELS],
    ["stage", STAGES],
    ["elapsed", ELAPSED],
    ["failed_before", FAILED_BEFORE],
    ["features key", FEATURES],
    ["features value", FEATURE_STAGES],
    ["prompt", PROMPTS],
    ["answer", ANSWERS],
    ["reason", REASONS],
  ] as Array<[string, readonly string[]]>)("agrees on the %s values", (field, expected) => {
    expect(enumFromRow(rows, field)).toEqual([...expected]);
  });

  it("publishes no shared value row the validator does not know", () => {
    expect(rows).toHaveLength(12);
  });

  it("agrees on the event names and the per-batch limits", () => {
    const headings = [...SECTION.matchAll(/^### `([a-z_]+)`$/gm)].map((match) => match[1]);
    expect(headings).toEqual([...LOCAL_EVENT_NAMES]);
    const events = SECTION.match(/`events` holds between (\d+) and (\d+) events/);
    expect(events?.slice(1).map(Number)).toEqual([LOCAL_MIN_EVENTS, LOCAL_MAX_EVENTS]);
    const singletons = SECTION.match(/at most one each of ([^.]*?), at most (\d+) `model_outcome` events and at\s+most (\d+) `feedback_response` events/);
    expect(singletons).not.toBeNull();
    expect([...(singletons as RegExpMatchArray)[1].matchAll(/`([a-z_]+)`/g)].map((match) => match[1]))
      .toEqual([...LOCAL_SINGLETON_EVENTS]);
    expect(Number((singletons as RegExpMatchArray)[2])).toBe(MAX_MODEL_OUTCOMES);
    expect(Number((singletons as RegExpMatchArray)[3])).toBe(MAX_FEEDBACK_RESPONSES);
    const surfaces = (pattern: RegExp) =>
      [...(SECTION.match(pattern)?.[1] ?? "").matchAll(/`([a-z-]+)`/g)].map((match) => match[1]);
    expect(surfaces(/`shell_usage` requires surface ([^.]*)\./)).toEqual([...SHELL_SURFACES]);
    expect(surfaces(/`provider_picker_usage` requires surface ([^.]*)\./)).toEqual([...PICKER_SURFACES]);
  });

  it("agrees on the integer ranges", () => {
    const range = (pattern: RegExp) => SECTION.match(pattern)?.slice(1).map(Number);
    expect(range(/`days_ago`: an integer from (\d+) to (\d+)\./)).toEqual([0, MAX_DAYS_AGO]);
    expect(range(/Otherwise an integer from (\d+) to (\d+): the number of UTC days since the track's\s+previous active day/)).toEqual([1, MAX_GAP_DAYS]);
    expect(range(/`age_days`: an integer from (\d+) to (\d+)\./)).toEqual([0, MAX_AGE_DAYS]);
    expect(range(/Each event has (\d+) to (\d+)\s+opens/)).toEqual([1, MAX_PICKER_OPENS]);
    expect(range(/`age_days` is at most (\d+)/)).toEqual([MAX_FIRST_RETURN_DAYS]);
    expect([...SECTION.matchAll(/`days_ago` is an integer from (\d+) to (\d+)\./g)].map((match) => [Number(match[1]), Number(match[2])]))
      .toEqual([[0, MAX_DAYS_AGO], [0, MAX_DAYS_AGO]]);
  });

  it("agrees on the schema 7 version bounds", () => {
    const bounds = SECTION.match(/major at most (\d+), minor at most (\d+) and\s+patch at most (\d+)/);
    expect(bounds?.slice(1).map(Number)).toEqual([
      LOCAL_MAX_VERSION_MAJOR, LOCAL_MAX_VERSION_MINOR, LOCAL_MAX_VERSION_PATCH,
    ]);
  });

  it("says a failed totals write stores nothing and is answered 503", () => {
    expect(SECTION).toContain("The collector waits for the totals write before it answers.");
    expect(SECTION).toMatch(/the collector answers `503` and\s+writes nothing, the picker row included/);
    expect(SECTION).toMatch(/the collector writes the picker row and then answers `204`/);
    expect(SECTION).toMatch(/totals database or the per-route rate limiter is\s+not attached/);
    expect(SECTION).not.toMatch(/after it has answered|and then writes the picker row/);
  });

  it("says the throwaway UUID is checked and discarded, never used as a key", () => {
    expect(SECTION).toMatch(/collector checks its format and discards it\. It is not stored, not logged\s+and not used as a rate-limit key/);
    expect(SECTION).not.toMatch(/key of the per-value rate/);
    expect(SECTION).toMatch(/The limit keyed on `install_id` is not used for schema 7/);
  });

  it("agrees on the duplicate-fact rules, the counter cap and the gap rule", () => {
    expect(SECTION).toMatch(/never as the same fact twice: no two\s+`activity_day` events share scope, level, run class and `days_ago`; no two\s+`activation` events share stage and run class; no two `feature_day` events\s+share run class and `days_ago`; and no two `model_outcome` events share\s+provider and model/);
    const cap = SECTION.match(/Every counter in ([^.]*?) is at most (\d+) per batch/);
    expect(cap).not.toBeNull();
    expect([...(cap as RegExpMatchArray)[1].matchAll(/`([a-z_]+)`/g)].map((match) => match[1]))
      .toEqual(["outcome_usage", "model_outcome", "shell_usage", "client_health"]);
    expect(Number((cap as RegExpMatchArray)[2])).toBe(LOCAL_MAX_COUNTER);
    expect([...SECTION.matchAll(/whole numbers? from 0 to (\d+)/g)].map((match) => Number(match[1])))
      .toEqual([LOCAL_MAX_COUNTER, LOCAL_MAX_COUNTER, LOCAL_MAX_COUNTER]);
    expect(SECTION).not.toMatch(/32-bit/);
    expect(SECTION).toMatch(/`gap_days` is never\s+greater than `age_days`/);
  });

  it("agrees on the short operating system counter lists", () => {
    const kept = (metric: string) =>
      [...(SECTION.match(new RegExp(`\`${metric}\` keeps\\s+([^.]*)\\.`))?.[1] ?? "").matchAll(/`([a-z_]+)`/g)]
        .map((match) => match[1]);
    expect(kept("outcome_os")).toEqual([...OUTCOME_OS_COUNTER_FIELDS]);
    expect(kept("shell_os")).toEqual([...SHELL_OS_COUNTER_FIELDS]);
  });

  it("states the limit of marginal totals without claiming the impossible", () => {
    expect(SECTION).toMatch(/This limits what can be learned about one device\. It does\s+not make it impossible/);
    expect(SECTION).toMatch(/hides every\s+breakdown cell built from fewer than 20 reports/);
    expect(SECTION).toMatch(/access to the table\s+itself is restricted to operators/);
    expect(SECTION).not.toMatch(/cannot be\s+rebuilt/);
  });

  it("says keys are closed on write", () => {
    expect(SECTION).toMatch(/Anything else is stored as `other`, never as the\s+submitted string/);
    expect(SECTION).toMatch(/any other\s+version is stored as `other`/);
  });

  it("agrees on the storage table, metric for metric", () => {
    const metrics = tableAfter(SECTION, "### What the collector stores for schema 7")
      .map(([name]) => name)
      .filter((name) => name !== "Metric");
    expect(metrics).toEqual([...TALLY_METRICS]);
    const table = tableAfter(SECTION, "### What the collector stores for schema 7");
    const withReports = table.filter(([, rest]) => rest.includes(`\`${REPORTS_KEY}\``)).map(([name]) => name);
    expect(withReports).toEqual(["outcome", "outcome_os", "model", "shell", "shell_os", "health"]);
    const cells = (name: string) => (table.find(([metric]) => metric === name)?.[1] ?? "").split(" | ").slice(0, 3);
    expect(cells("shell")).toEqual(["surface", "empty", "version"]);
    expect(cells("shell_os")).toEqual(["surface", "os", "empty"]);
    expect(cells("outcome_os")).toEqual(["os", "run class", "empty"]);
    expect(SECTION).toContain("CREATE TABLE IF NOT EXISTS exact_daily (");
    expect(SECTION).toContain("PRIMARY KEY (day, metric, k1, k2, k3, k4)");
  });

  it("agrees on the ingest health values", () => {
    const listed = (pattern: RegExp) =>
      [...(SECTION.match(pattern)?.[1] ?? "").matchAll(/`([a-z_]+)`/g)].map((match) => match[1]);
    expect(listed(/the outcome \(([^)]*)\)/)).toEqual([...HEALTH_OUTCOMES]);
    expect(listed(/rejection one fixed class \(([^)]*)\)/)).toEqual([...HEALTH_REJECT_CLASSES]);
    expect(SECTION).toContain(`(otherwise \`${UNKNOWN_SCHEMA}\`)`);
  });

  it("says the client has not started local aggregates and keeps release, deployment and disclosure gated", () => {
    expect(SECTION).toMatch(/The client contains the code for these requests but does\s+not start it yet, so it keeps no `ledger\.json` and sends no schema 7 batch\./);
    expect(SECTION).toMatch(/Client reporting, collector\s+deployment and the updated disclosure are three separate steps, each pending\s+and each gated on its own approval/);
    expect(SECTION).toContain("A schema 7 batch carries **no installation identifier**");
  });
});
