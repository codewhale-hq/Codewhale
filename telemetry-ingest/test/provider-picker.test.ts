import { readFileSync } from "node:fs";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import worker from "../src/index";
import { LOCAL_SURFACES, OSES, PICKER_SURFACES, SURFACES, validateBatch, type Batch } from "../src/schema";
import { localHarness, postJson, tallyKey } from "./support";

const batch: Batch = JSON.parse(readFileSync(new URL("./golden/provider-picker-v7.json", import.meta.url), "utf8"));
const picker = batch.events[0];
const counts = (opens: unknown, selections: unknown) =>
  ({ ...batch, events: [{ ...picker, counters: { opens, selections } }] });

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"], now: new Date("2026-12-20T23:59:30Z") });
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("provider picker aggregate", () => {
  it.each(PICKER_SURFACES)("only stores the closed counts and dimensions on %s", async (surface) => {
    const outgoing = vi.fn();
    vi.stubGlobal("fetch", outgoing);
    const { env, written, tally, limited, ingestLimited } = localHarness({ rateLimit: true });
    for (let i = 0; i < 2; i++) {
      const response = await worker.fetch(postJson({ ...batch, surface }), env);
      expect(response.status).toBe(204);
      expect(await response.text()).toBe("");
    }
    expect(written).toHaveLength(2);
    expect(written[0].indexes).not.toEqual(written[1].indexes);
    for (const row of written) {
      expect(row.indexes).toEqual([expect.stringMatching(/^picker:[0-9a-f-]{36}$/)]);
      expect(row.blobs).toEqual(["provider_picker_usage", surface, ...Array(16).fill(""), "7", "9"]);
      expect(row.doubles).toEqual([6, 4, ...Array(18).fill(0)]);
      expect(JSON.stringify(row)).not.toContain(batch.install_id);
    }
    const day = "2026-12-20";
    const total = (k4: string) => tally?.totals.get(tallyKey({ day, metric: "picker", k1: surface, k2: "", k3: "", k4 }));
    expect([total("opens"), total("selections"), total("batches")]).toEqual([12, 8, 2]);
    expect(JSON.stringify(tally?.rows)).not.toContain(batch.install_id);
    expect(ingestLimited).toHaveLength(2);
    expect(limited).toEqual([]);
    expect(outgoing).not.toHaveBeenCalled();
  });

  it("applies the route rate limit before writing and never the per-install limit", async () => {
    const blocked = localHarness({ ingestRateLimit: false });
    expect((await worker.fetch(postJson(batch), blocked.env)).status).toBe(429);
    expect(blocked.written).toHaveLength(0);
    expect(blocked.tally?.batches).toBe(0);
    const ignored = localHarness({ rateLimit: false });
    expect((await worker.fetch(postJson(batch), ignored.env)).status).toBe(204);
    expect(ignored.limited).toEqual([]);
    expect(ignored.written).toHaveLength(1);
  });

  it("accepts a dismissal, the maximum count and a real operating system", () => {
    expect(validateBatch(counts(1, 0)).ok).toBe(true);
    expect(validateBatch(counts(200, 200)).ok).toBe(true);
    for (const os of OSES) expect(validateBatch({ ...batch, os }).ok, os).toBe(true);
  });

  it("refuses invalid totals, other surfaces, extra fields and fingerprinting before any write", async () => {
    const invalid = [
      ...SURFACES.filter((s) => !(PICKER_SURFACES as readonly string[]).includes(s)).map((surface) => ({ ...batch, surface })),
      { ...batch, notice_version: 8 }, { ...batch, install_id: "invalid" },
      { ...batch, url: "/path" }, { ...batch, git_sha: "0123456789ab" }, { ...batch, tty: true },
      { ...batch, os: "plan9" }, { ...batch, arch: "aarch64" }, { ...batch, libc: "gnu" },
      { ...batch, events: [] }, { ...batch, events: [picker, picker] },
      { ...batch, events: [{ event: "session_start", source: "interactive" }] },
      { ...batch, events: [{ ...picker, provider: "private" }] },
      { ...batch, events: [{ ...picker, counters: { opens: 2, selections: 1, query: "private" } }] },
      counts(0, 0), counts(1, 2), counts(201, 0),
      ...[undefined, null, true, "1", -1, 0.5, 4294967296].flatMap((n) => [counts(n, 0), counts(1, n)]),
    ];
    expect(LOCAL_SURFACES.filter((s) => !(PICKER_SURFACES as readonly string[]).includes(s))).toEqual([
      "exec", "serve", "mcp-server", "vscode-extension",
    ]);
    const { env, written, tally } = localHarness();
    for (const [index, body] of invalid.entries()) {
      const response = await worker.fetch(postJson(body), env);
      expect(response.status, `case ${index}`).toBe(400);
      expect(await response.text()).toBe("");
    }
    expect(written).toHaveLength(0);
    expect(tally?.batches).toBe(0);
  });

  it.each([1, 2, 3, 4, 5, 6])("keeps picker data out of schema %i", (version) => {
    const path = version === 5 ? "./golden/browser-v5.json" : `../../crates/telemetry/tests/golden/v${version}.json`;
    const old = JSON.parse(readFileSync(new URL(path, import.meta.url), "utf8"));
    expect(validateBatch(old).ok).toBe(true);
    expect(validateBatch({ ...old, events: [picker] }).ok).toBe(false);
  });
});
