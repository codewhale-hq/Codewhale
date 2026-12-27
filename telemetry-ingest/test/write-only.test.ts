import { readFileSync, readdirSync } from "node:fs";
import { fileURLToPath } from "node:url";

import { describe, expect, it } from "vitest";

import { TALLY_ROWS_PER_STATEMENT, tallySql } from "../src/tally";

const ROOT = fileURLToPath(new URL("..", import.meta.url));

const SOURCES: Array<[string, string]> = readdirSync(`${ROOT}src`)
  .filter((name) => name.endsWith(".ts"))
  .map((name) => [`src/${name}`, readFileSync(`${ROOT}src/${name}`, "utf8")] as [string, string]);

const CONFIG = readFileSync(`${ROOT}wrangler.jsonc`, "utf8");

const READS: Array<[string, RegExp]> = [
  ["a SELECT statement", /\bselect\b/i],
  ["a statement that returns rows", /\bRETURNING\b/],
  ["a PRAGMA", /\bpragma\b/i],
  ["a statement that removes rows", /\b(DELETE\s+FROM|DROP\s+TABLE|TRUNCATE)\b/i],
  ["a statement that rewrites rows", /\bUPDATE\s+\w+\s+SET\b/i],
  ["D1 first()", /\.\s*first\s*\(/],
  ["D1 all()", /\.\s*all\s*\(/],
  ["D1 raw()", /\.\s*raw\s*\(/],
  ["D1 run()", /\.\s*run\s*\(/],
  ["D1 exec()", /\.\s*exec\s*\(/],
  ["D1 dump()", /\.\s*dump\s*\(/],
  ["D1 withSession()", /\.\s*withSession\s*\(/],
  ["the Analytics Engine SQL API", /analytics_engine\/sql/],
];

describe("write-only storage, structurally", () => {
  it.each(READS)("the ingest source never contains %s", (_label, pattern) => {
    for (const [name, source] of SOURCES) {
      expect(pattern.test(source), `${name} matches ${pattern}: this Worker never reads what it stores`).toBe(false);
    }
  });

  it("limits outbound requests to the legacy processor's batch endpoint", () => {
    const requests = SOURCES.flatMap(([name, source]) =>
      [...source.matchAll(/(?<!async )\bfetch\s*\(([^,\n]*)/g)].map((match) => [name, match[1]]));
    expect(requests).toEqual([["src/posthog.ts", "`${config.POSTHOG_HOST}/batch/`"]]);
  });

  it("prepares only the additive upsert, in one to fourteen rows", () => {
    const prepared = SOURCES.flatMap(([name, source]) =>
      [...source.matchAll(/\.\s*prepare\s*\(\s*([A-Za-z_]+)/g)].map((match) => [name, match[1]]));
    expect(prepared).toEqual([["src/tally.ts", "tallySql"]]);
    const builder = SOURCES.find(([name]) => name === "src/tally.ts")?.[1].match(/export function tallySql[\s\S]*?\n}\n/)?.[0] ?? "";
    expect(builder).toContain("INSERT INTO exact_daily (day, metric, k1, k2, k3, k4, value) VALUES ");
    expect(builder).toContain("ON CONFLICT(day, metric, k1, k2, k3, k4) DO UPDATE SET value = value + excluded.value");
    expect(TALLY_ROWS_PER_STATEMENT * 7).toBeLessThan(100);
    for (let rows = 1; rows <= TALLY_ROWS_PER_STATEMENT; rows += 1) {
      const sql = tallySql(rows);
      expect(sql).toMatch(/^INSERT INTO exact_daily \(day, metric, k1, k2, k3, k4, value\) VALUES \(\?, \?, \?, \?, \?, \?, \?\)(, \(\?, \?, \?, \?, \?, \?, \?\))* ON CONFLICT\(day, metric, k1, k2, k3, k4\) DO UPDATE SET value = value \+ excluded\.value$/);
      expect(sql.match(/\?/g)).toHaveLength(rows * 7);
      expect(sql).not.toMatch(/;|select|returning|delete|drop/i);
    }
  });

  it("sends statements only through batch and discards what comes back", () => {
    const calls = SOURCES.flatMap(([name, source]) =>
      [...source.matchAll(/\bdb\s*\.\s*(\w+)\s*\(/g)].map((match) => `${name}:${match[1]}`));
    expect(calls.sort()).toEqual(["src/tally.ts:batch", "src/tally.ts:prepare"]);
    const tally = SOURCES.find(([name]) => name === "src/tally.ts")?.[1] ?? "";
    expect(tally).toMatch(/batch\(statements: D1StatementLike\[\]\): Promise<unknown>;/);
    expect(tally).toMatch(/export async function writeTally\([^)]*\): Promise<void>/);
    expect(tally).not.toMatch(/(const|let|return)\s[^;]*await db\.batch/);
  });

  it("keeps the database handle inside the tally writer and the handler", () => {
    for (const [name, source] of SOURCES) {
      const touches = /\bD1Like\b|\.TALLY\b/.test(source);
      expect(touches, name).toBe(name === "src/tally.ts" || name === "src/index.ts");
    }
    const handler = SOURCES.find(([name]) => name === "src/index.ts")?.[1] ?? "";
    expect([...handler.matchAll(/env\.TALLY\b/g)]).toHaveLength(1);
    expect(handler).toMatch(/writeTally\(tally, increments\)/);
    expect(handler).toMatch(/const tallied = await writeTally\(tally, increments\)/);
  });

  it("builds totals and health counts without the request in scope", () => {
    for (const name of ["src/tally.ts", "src/health.ts"]) {
      const source = SOURCES.find(([file]) => file === name)?.[1] ?? "";
      expect(source.length, name).toBeGreaterThan(0);
      expect(/\brequest\b/i.test(source), `${name} can see a request`).toBe(false);
      expect(/\bheaders\b/i.test(source), `${name} can see headers`).toBe(false);
    }
  });

  it("binds one database, write-only by construction, and one health dataset", () => {
    const databases = [...CONFIG.matchAll(/"binding"\s*:\s*"([A-Z_]+)"/g)].map((match) => match[1]);
    expect(databases).toEqual(["TELEMETRY", "HEALTH", "TALLY"]);
    expect(CONFIG).toMatch(/"d1_databases"\s*:\s*\[\s*\{\s*"binding"\s*:\s*"TALLY",\s*"database_name"\s*:\s*"codewhale-telemetry-stats",\s*"database_id"\s*:\s*"00000000-0000-0000-0000-000000000000"\s*\}\s*\]/);
    expect(CONFIG).toMatch(/"binding"\s*:\s*"HEALTH",\s*"dataset"\s*:\s*"codewhale_telemetry_health"/);
    expect(CONFIG).not.toMatch(/"migrations_dir"\s*:/);
    expect(CONFIG).toMatch(/"vars"\s*:\s*\{\s*"LOCAL_VERSION_LINES"\s*:\s*"0\.10,0\.11"\s*\}/);
  });
});
