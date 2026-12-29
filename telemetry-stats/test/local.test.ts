import { spawnSync } from "node:child_process";
import type { AddressInfo } from "node:net";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { main, parseOptions, readOnlyRunner } from "../scripts/local.mjs";

const SCRIPT = fileURLToPath(new URL("../scripts/local.mjs", import.meta.url));
const run = (args: string[], env: Record<string, string>) => spawnSync(process.execPath, [SCRIPT, ...args], { env: { PATH: process.env.PATH ?? "", ...env }, encoding: "utf8", timeout: 20_000 });

describe("local runner", () => {
  it("refuses to start when ACCESS_AUD is set", () => {
    expect(() => parseOptions(["--fixture"], { ACCESS_AUD: "aud-123" })).toThrow(/ACCESS_AUD is set/);
    const child = run(["--fixture"], { ACCESS_AUD: "aud-123" });
    expect(child.status).toBe(1);
    expect(child.stderr).toContain("ACCESS_AUD is set");
    expect(child.stdout).toBe("");
  });

  it("refuses any host that is not loopback and always binds 127.0.0.1", () => {
    for (const host of ["0.0.0.0", "192.168.1.20", "stats.codewhale.net", "::"]) {
      expect(() => parseOptions(["--fixture", "--host", host], {}), host).toThrow(/refusing to bind/);
    }
    for (const host of ["127.0.0.1", "localhost", "::1"]) expect(parseOptions(["--fixture", "--host", host], {}).host).toBe("127.0.0.1");
    const child = run(["--fixture", "--host", "0.0.0.0"], {});
    expect(child.status).toBe(1);
    expect(child.stderr).toContain("refusing to bind 0.0.0.0");
  });

  it("needs exactly one mode, valid options and credentials for the live mode", () => {
    expect(() => parseOptions([], {})).toThrow(/choose --fixture or --live-readonly/);
    expect(() => parseOptions(["--fixture", "--live-readonly"], {})).toThrow(/not both/);
    expect(() => parseOptions(["--fixture", "--port", "99999"], {})).toThrow(/--port/);
    expect(() => parseOptions(["--fixture", "--scenario", "prod"], {})).toThrow(/--scenario/);
    expect(() => parseOptions(["--fixture", "--deploy"], {})).toThrow(/unknown argument/);
    expect(() => parseOptions(["--live-readonly"], {})).toThrow(/CF_ACCOUNT_ID and CF_API_TOKEN/);
    expect(() => parseOptions(["--live-readonly", "--db", "/nonexistent/exact.sqlite"], { CF_ACCOUNT_ID: "a", CF_API_TOKEN: "t" })).toThrow(/does not exist/);
    expect(parseOptions(["--live-readonly"], { CF_ACCOUNT_ID: "a", CF_API_TOKEN: "t" })).toMatchObject({ mode: "live", host: "127.0.0.1", port: 8787 });
    expect(parseOptions(["--fixture", "--scenario", "today", "--port", "9001"], {})).toMatchObject({ mode: "fixture", scenario: "today", port: 9001 });
  });

  it("only lets single SELECT statements through to the SQL API", async () => {
    const seen: string[] = [];
    const runner = readOnlyRunner({ source: "rest", run: async (sql: string) => (seen.push(sql), [{ ok: 1 }]) });
    expect(await runner.run("SELECT count() FROM codewhale_telemetry")).toEqual([{ ok: 1 }]);
    for (const sql of ["DROP TABLE codewhale_telemetry", "INSERT INTO t VALUES (1)", "SELECT 1; DROP TABLE t", " delete from t"]) await expect(runner.run(sql)).rejects.toThrow(/SELECT statements only/);
    expect(seen).toEqual(["SELECT count() FROM codewhale_telemetry"]);
  });

  it("serves the dashboard and the API on loopback without Access, as production looks today", async () => {
    const server = await main(["--fixture", "--scenario", "today", "--port", "18791"], {});
    try {
      const address = server.address() as AddressInfo;
      expect(address.address).toBe("127.0.0.1");
      const overview = await fetch(`http://127.0.0.1:${address.port}/api/v2/overview?days=7`);
      expect(overview.status).toBe(200);
      const body = await overview.json();
      expect(body.data_through).toBe("2026-12-19");
      expect(body.headline.source).toBe("legacy");
      expect(body.sources.exact).toMatchObject({ available: true, has_data: false });
      expect(body.trust.grade).toBe("poor");
      const page = await fetch(`http://127.0.0.1:${address.port}/`);
      expect(page.status).toBe(200);
      expect(page.headers.get("content-type")).toContain("text/html");
      expect(page.headers.get("content-security-policy")).toContain("default-src 'none'");
      expect((await fetch(`http://127.0.0.1:${address.port}/../package.json`)).status).toBe(404);
      expect((await fetch(`http://127.0.0.1:${address.port}/api/v2/overview`, { method: "POST" })).status).toBe(405);
    } finally {
      await new Promise((done) => server.close(done));
    }
  }, 30_000);
});
