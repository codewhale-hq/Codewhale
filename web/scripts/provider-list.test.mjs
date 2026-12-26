import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { validateRegistrySource } from "./facts-publish.mjs";
import { buildProviderList } from "./provider-list.mjs";

const cwd = fileURLToPath(new URL("../../", import.meta.url));
const ref = execFileSync("git", ["rev-parse", "HEAD"], { cwd, encoding: "utf8" }).trim();
const file = "crates/config/assets/provider_descriptors.json";
const input = execFileSync("git", ["show", `${ref}:${file}`], { cwd });
const descriptors = JSON.parse(input);
const generatedAt = "2026-12-26T00:00:00Z";
const revision = Date.parse(generatedAt) / 1000;
const settings = { ref, revision, generatedAt };
const list = buildProviderList(settings);
const sha256 = (bytes) => `sha256:${createHash("sha256").update(bytes).digest("hex")}`;

test("the exact committed public provider identities cannot configure or admit connections", () => {
  const builtins = descriptors.providers.filter((row) => row.web && !row.retired && !row.internal_only && row.id !== "custom");
  const templates = descriptors.descriptors.filter((row) => !row.retired && !row.internal_only && row.id !== "custom");
  assert.deepEqual(validateRegistrySource(list), []);
  assert.equal(list.source.engine.commit, ref);
  assert.equal(list.source.engine.files[file], sha256(input));
  assert.equal(list.counts.providers_builtin, builtins.length);
  assert.equal(list.counts.providers_descriptor, templates.length);
  assert.equal(list.counts.providers, list.providers.length);
  assert.deepEqual(list.providers.map((row) => row.id).sort(), [...builtins, ...templates].map((row) => row.id).sort());
  assert.deepEqual(list.models, []);
  assert.deepEqual(list.offerings, []);
  assert.deepEqual(list.dialects, {});
  assert.deepEqual(list.engine_compat, {});
  assert.equal(Object.hasOwn(list, "not_after"), false);
  const names = new Set(list.providers.map((provider) => provider.id.toLowerCase()));
  for (const row of list.providers) {
    assert.deepEqual(Object.keys(row).sort(), ["aliases", "id", "label", "origin"]);
    const source = (row.origin === "builtin" ? builtins : templates).find((item) => item.id === row.id);
    assert.equal(row.label, source.label);
    for (const alias of row.aliases) {
      assert.ok(source.aliases.includes(alias));
      assert.equal(names.has(alias.toLowerCase()), false);
      names.add(alias.toLowerCase());
    }
  }
  assert.ok(list.providers.find((row) => row.id === "tencent").aliases.includes("tencent-tokenhub"));
});

test("the Platform digest covers implicit descriptor defaults without publishing them", () => {
  const providers = list.providers.map(({ aliases, id, label, origin }) => origin === "builtin"
    ? { aliases, id, label, origin }
    : { aliases, auth: { env_vars: [id.toUpperCase().replaceAll("-", "_") + "_API_KEY"], secret_slot: id },
      id, label, origin, wire_policy: "openai-compatible" });
  const content = { dialects: {}, engine_compat: {}, models: [], offerings: [], providers };
  assert.equal(list.content_hash, sha256(JSON.stringify(content, null, 2) + "\n"));
  const later = buildProviderList({ ref, revision: revision + 1, generatedAt: "2026-12-26T00:00:01Z" });
  assert.equal(later.content_hash, list.content_hash);
  assert.equal(later.revision, revision + 1);
});

test("the command accepts a pinned commit and requires matching explicit whole-second timestamps", () => {
  const output = execFileSync(process.execPath, ["web/scripts/provider-list.mjs", "--ref", ref,
    "--revision", String(revision), "--generated-at", generatedAt], { cwd });
  assert.deepEqual(JSON.parse(output), list);
  for (const invalid of [{ ref: "" }, { revision: 0 }, { revision: revision + 1 }, { generatedAt: undefined },
    { generatedAt: "2026-12-26T00:00:00.000Z" }]) {
    assert.throws(() => buildProviderList({ ...settings, ...invalid }), /--generated-at/);
  }
});
