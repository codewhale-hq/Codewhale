import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { checkReleaseDocs, RELEASE_DOCS_FORMAT, releaseDocsIndex, releaseTopics } from "./release-docs-lib.mjs";
import { BASELINE_FORMAT, checkReleaseBaseline } from "./release-baseline-lib.mjs";

const release = { tag: "v0.10.3", version: "0.10.3" };

test("reorganizing live guides preserves the sources selected at the release tag", () => {
  const tagged = `[{ id: "account", slug: "account", repoSource: ["docs/CONFIG.md", "docs/AUTH.md"] }]`;
  const current = [
    { id: "account", slug: "account", repoSource: ["docs/ACCOUNT.md"] },
    { id: "new", slug: "new", repoSource: ["docs/NEW.md"] },
  ];
  const [account, added] = releaseTopics(current, tagged);
  assert.deepEqual(account.repoSource, ["docs/CONFIG.md", "docs/AUTH.md"]);
  assert.deepEqual(current[0].repoSource, ["docs/ACCOUNT.md"]);
  assert.deepEqual(added, current[1]);
  assert.throws(() => releaseTopics(current, "[]"), /empty docs registry/);
});

function sampleSnapshot(content = "# Stale doc\n") {
  return {
    format: RELEASE_DOCS_FORMAT,
    tag: release.tag,
    version: release.version,
    topics: [
      {
        id: "runtime",
        slug: "runtime",
        sources: [
          {
            path: "docs/RUNTIME.md",
            sha256: createHash("sha256").update(content).digest("hex"),
            content,
          },
        ],
        missing: [],
      },
    ],
    omitted: [],
  };
}

function sampleBaseline(toolCount = 70) {
  return {
    format: BASELINE_FORMAT,
    tag: release.tag,
    version: release.version,
    features: [],
    providers: [],
    models: [],
    toolCount,
  };
}

test("checkReleaseDocs fails closed when derived is null even for a self-consistent snapshot", () => {
  const snapshot = sampleSnapshot();
  const registry = [{ slug: "runtime" }];
  const index = releaseDocsIndex(snapshot);

  const problems = checkReleaseDocs(snapshot, release, registry, null, index);
  assert.equal(problems.length, 1);
  assert.match(problems[0], /could not be verified/);

  assert.deepEqual(checkReleaseDocs(snapshot, release, registry, snapshot, index), []);
  assert.deepEqual(checkReleaseDocs(snapshot, release, registry, null, index, { allowShallow: true }), []);
  assert.equal(
    checkReleaseDocs(snapshot, release, registry, sampleSnapshot("# Tagged doc\n"), index).length,
    1,
  );
});

test("checkReleaseBaseline fails closed when derived baseline is null even for a tag-matching baseline", () => {
  const committed = sampleBaseline(70);

  const problems = checkReleaseBaseline(committed, release, null);
  assert.equal(problems.length, 1);
  assert.match(problems[0], /could not be verified/);

  assert.deepEqual(checkReleaseBaseline(committed, release, sampleBaseline(70)), []);
  assert.deepEqual(checkReleaseBaseline(committed, release, null, { allowShallow: true }), []);
  assert.equal(checkReleaseBaseline(committed, release, sampleBaseline(78)).length, 1);
});

test("the website CLI consumes Wrangler's build output without uploading it", (t) => {
  const root = fileURLToPath(new URL("../", import.meta.url));
  const cwd = mkdtempSync(join(root, ".build-check-"));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  writeFileSync(join(cwd, "cloudflare.config.ts"), `
    import { defineConfig } from "cf/config";
    export default defineConfig({ worker: {
      name: "build-check", entrypoint: "worker.js", compatibilityDate: "2025-04-01"
    } });
  `);
  writeFileSync(join(cwd, "worker.js"), "export default { fetch() { return new Response('ok'); } };");
  const env = {
    PATH: process.env.PATH, SystemRoot: process.env.SystemRoot,
    HOME: cwd, USERPROFILE: cwd, XDG_CONFIG_HOME: cwd, CI: "1",
    WRANGLER_SEND_METRICS: "false", DO_NOT_TRACK: "1",
  };
  for (const [bin, ...args] of [
    ["wrangler/bin/cf-wrangler.js", "build"],
    ["cf/bin/cf", "deploy", "--prebuilt", "--dry-run"],
  ]) {
    execFileSync(process.execPath, [join(root, "node_modules", bin), ...args], {
      cwd, env, timeout: 30_000, stdio: "pipe",
    });
  }
});
