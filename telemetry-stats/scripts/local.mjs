#!/usr/bin/env node
import { createReadStream, existsSync, statSync } from "node:fs";
import { createServer } from "node:http";
import { dirname, extname, join, normalize, resolve, sep } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const PUBLIC = join(ROOT, "public");
const LOOPBACK = new Set(["127.0.0.1", "localhost", "::1", "[::1]"]);
const FIXTURE_NOW = "2026-12-20T12:00:00Z";
const TYPES = {
  ".html": "text/html; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".mjs": "text/javascript; charset=utf-8",
  ".svg": "image/svg+xml",
  ".woff2": "font/woff2",
  ".txt": "text/plain; charset=utf-8",
  ".json": "application/json; charset=utf-8",
};

export const USAGE = `Usage: node scripts/local.mjs (--fixture [--scenario transition|today] | --live-readonly [--db <sqlite file>]) [--port 8787] [--now <ISO time>]

Serves the founder dashboard on 127.0.0.1 only, without Cloudflare Access.
  --fixture        simulated schema 7 totals in memory plus a canned legacy bridge shaped like production
                   (--scenario today leaves the exact totals empty, as production is before the client release)
  --live-readonly  legacy bridge from Analytics Engine over the SQL API (CF_ACCOUNT_ID, CF_API_TOKEN; SELECT only);
                   exact totals from a local SQLite file, empty by default`;

function fail(message) {
  throw new Error(message);
}

export function parseOptions(argv, env) {
  if (String(env.ACCESS_AUD ?? "").trim() !== "") {
    fail("ACCESS_AUD is set. The local runner serves without Access and refuses to start in an environment configured for the deployed Worker.");
  }
  const options = { mode: null, scenario: "transition", port: 8787, host: "127.0.0.1", db: null, now: null };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    const value = () => {
      i += 1;
      return argv[i] === undefined ? fail(`${arg} needs a value`) : argv[i];
    };
    if (arg === "--fixture") options.mode = options.mode === "live" ? fail("choose --fixture or --live-readonly, not both") : "fixture";
    else if (arg === "--live-readonly") options.mode = options.mode === "fixture" ? fail("choose --fixture or --live-readonly, not both") : "live";
    else if (arg === "--scenario") options.scenario = value();
    else if (arg === "--port") options.port = Number(value());
    else if (arg === "--host") options.host = value();
    else if (arg === "--db") options.db = value();
    else if (arg === "--now") options.now = value();
    else fail(`unknown argument ${arg}`);
  }
  if (options.mode === null) fail("choose --fixture or --live-readonly");
  if (!LOOPBACK.has(options.host)) fail(`refusing to bind ${options.host}: the local runner has no access control and binds loopback only`);
  options.host = "127.0.0.1";
  if (!Number.isInteger(options.port) || options.port < 1 || options.port > 65_535) fail("--port must be 1..65535");
  if (!["transition", "today"].includes(options.scenario)) fail("--scenario must be transition or today");
  if (options.now !== null && Number.isNaN(Date.parse(options.now))) fail("--now must be an ISO time");
  if (options.mode === "live") {
    if (!String(env.CF_ACCOUNT_ID ?? "").trim() || !String(env.CF_API_TOKEN ?? "").trim()) fail("--live-readonly needs CF_ACCOUNT_ID and CF_API_TOKEN (Account Analytics Read)");
    if (options.db !== null && !existsSync(options.db)) fail(`--db ${options.db} does not exist`);
  }
  return options;
}

export function readOnlyRunner(runner) {
  return {
    source: runner.source,
    async run(sql) {
      if (!/^\s*SELECT\b/i.test(sql) || sql.includes(";")) fail("the local runner sends single SELECT statements only");
      return runner.run(sql);
    },
  };
}

export async function loadWorker() {
  const { build } = await import("esbuild");
  const result = await build({
    stdin: {
      contents: 'export { route } from "./src/index.ts"; export { createRunner } from "./src/sql.ts"; export { collectLegacy } from "./src/legacy.ts";',
      resolveDir: ROOT,
      loader: "ts",
    },
    bundle: true,
    format: "esm",
    platform: "neutral",
    target: "es2022",
    write: false,
    logLevel: "silent",
  });
  return import(`data:text/javascript;base64,${Buffer.from(result.outputFiles[0].contents).toString("base64")}`);
}

export function assets() {
  return {
    async fetch(request) {
      const url = new URL(request.url);
      const file = join(PUBLIC, normalize(decodeURIComponent(url.pathname === "/" ? "/index.html" : url.pathname)));
      if (!file.startsWith(PUBLIC + sep) || !existsSync(file) || !statSync(file).isFile()) {
        return new Response("Not found", { status: 404, headers: { "content-type": "text/plain; charset=utf-8" } });
      }
      const chunks = [];
      for await (const chunk of createReadStream(file)) chunks.push(chunk);
      return new Response(Buffer.concat(chunks), { headers: { "content-type": TYPES[extname(file)] ?? "application/octet-stream" } });
    },
  };
}

export async function fixtureEnvironment(scenario) {
  const { openDatabase, asD1 } = await import("../test/support/sqlite-d1.mjs");
  const { simulate } = await import("../test/support/simulate.mjs");
  const { createSqliteSink } = await import("../test/support/tally.mjs");
  const { legacyFixture } = await import("../test/support/legacy-fixture.mjs");
  const database = openDatabase();
  let simulation = null;
  if (scenario === "transition") {
    database.exec("BEGIN");
    simulation = simulate({}, createSqliteSink(database));
    database.exec("COMMIT");
    const note = database.prepare("INSERT OR IGNORE INTO annotations (day, kind, label) VALUES (?, ?, ?)");
    note.run(simulation.release.day, "release", `v${simulation.release.version}`);
    note.run(simulation.days[simulation.days.length - 40], "incident", "Provider outage, 2 h");
    note.run(simulation.days[simulation.days.length - 19], "note", "New quickstart published");
  }
  return {
    env: { DB: asD1(database, { readOnly: true }), ASSETS: assets() },
    sources: { legacy: async (window) => legacyFixture(window, { interactiveScale: scenario === "transition" ? 2.2 : 1 }) },
    simulation,
  };
}

export async function liveEnvironment(worker, options, env) {
  const { openDatabase, asD1 } = await import("../test/support/sqlite-d1.mjs");
  const database = options.db ? openDatabase(options.db, { readOnly: true }) : openDatabase();
  const runner = readOnlyRunner(worker.createRunner({ CF_ACCOUNT_ID: env.CF_ACCOUNT_ID, CF_API_TOKEN: env.CF_API_TOKEN }));
  return {
    env: { DB: asD1(database, { readOnly: true }), ASSETS: assets() },
    sources: { legacy: (window) => worker.collectLegacy(runner, window) },
  };
}

export function createHandler(worker, environment, now) {
  return async (req, res) => {
    try {
      const request = new Request(`http://127.0.0.1${req.url}`, { method: req.method });
      const response = await worker.route(request, environment.env, now(), environment.sources);
      res.writeHead(response.status, Object.fromEntries(response.headers));
      res.end(req.method === "HEAD" ? undefined : Buffer.from(await response.arrayBuffer()));
    } catch (error) {
      res.writeHead(500, { "content-type": "application/json; charset=utf-8" });
      res.end(JSON.stringify({ error: "local_runner_failed", detail: String(error?.message ?? error).slice(0, 200) }));
    }
  };
}

export async function main(argv = process.argv.slice(2), env = process.env) {
  const options = parseOptions(argv, env);
  const worker = await loadWorker();
  const environment = options.mode === "fixture" ? await fixtureEnvironment(options.scenario) : await liveEnvironment(worker, options, env);
  const fixed = options.now ?? (options.mode === "fixture" ? FIXTURE_NOW : null);
  const server = createServer(createHandler(worker, environment, () => (fixed ? new Date(fixed) : new Date())));
  await new Promise((done, reject) => {
    server.once("error", reject);
    server.listen(options.port, options.host, done);
  });
  console.log(`Founder dashboard (${options.mode === "fixture" ? `fixture, ${options.scenario}` : "live, read-only"}) at http://${options.host}:${options.port}/ with no access control, loopback only`);
  return server;
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  main().catch((error) => {
    console.error(String(error?.message ?? error));
    console.error(USAGE);
    process.exit(1);
  });
}
