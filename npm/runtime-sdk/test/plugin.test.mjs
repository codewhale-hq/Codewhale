import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import test from "node:test";
import { createPluginFiles } from "@codewhale/runtime-sdk/plugin";

const base = { name: "handoff", version: "1.0.0-rc.1+local", description: "Summarize changes" };
const brief = {
  name: "brief", description: "Summarize\n---\ninvocation: auto",
  body: "List affected files.", contains: ["affected files"], excludes: ["git push"],
};

test("builds a standard plugin with explicit skills and a versioned evaluation suite", () => {
  const files = createPluginFiles({ ...base, skills: [brief] });
  assert.equal(files.size, 3);
  assert.deepEqual(JSON.parse(files.get("plugin.json")), {
    $schema: "https://agent-plugins.org/schemas/plugin.json", ...base,
  });
  const skill = files.get("skills/brief/SKILL.md");
  assert.deepEqual(skill.split("\n").filter((line) => line.startsWith("invocation:")), ["invocation: explicit-only"]);
  assert.ok(skill.endsWith("\nList affected files.\n"));
  assert.deepEqual(JSON.parse(files.get("plugin.eval.json")), {
    version: 1, cases: [{ skill: "brief", contains: brief.contains, excludes: brief.excludes }],
  });
});

test("reproduces the shipped native manifest and copies the module as text", () => {
  const example = new URL("../../../docs/examples/plugins/hello-extension/", import.meta.url);
  const expected = JSON.parse(readFileSync(new URL("plugin.json", example), "utf8"));
  const { name, version, description, license } = expected;
  const source = readFileSync(new URL("hello.mts", example), "utf8");
  const files = createPluginFiles({ name, version, description, license, native: { path: "hello.mts", source } });
  assert.equal(files.size, 2);
  assert.deepEqual(JSON.parse(files.get("plugin.json")), expected);
  assert.equal(files.get("hello.mts"), source);
});

test("the exported JSON Schema matches the CLI documentation", () => {
  const path = createRequire(import.meta.url).resolve("@codewhale/runtime-sdk/plugin-eval.schema.json");
  const schema = new URL("../../../docs/schemas/plugin-eval.schema.json", import.meta.url);
  assert.deepEqual(readFileSync(path), readFileSync(schema));
});

test("rejects undeclared fields, unsafe locations, duplicate skills and bad versions", () => {
  const valid = { ...base, skills: [brief] };
  for (const name of ["a--b", "hello..there", "x".repeat(65), "../here", "NUL", "a\nb", "aux"]) {
    assert.throws(() => createPluginFiles({ ...valid, name }), TypeError);
    assert.throws(() => createPluginFiles({ ...base, skills: [{ ...brief, name }] }), TypeError);
  }
  for (const path of ["../plugin.mts", ".hidden.js", "sub/entry.js", "nul.js", "a.exe", "/a.js", "a\\b.js"]) {
    assert.throws(() => createPluginFiles({ ...base, native: { path, source: "ok" } }), TypeError);
  }
  for (const version of ["1.2", "01.0.0", "1.2.3-rc.01", "18446744073709551616.0.0", "v1.2.3", "1.2.3+"]) {
    assert.throws(() => createPluginFiles({ ...valid, version }), TypeError);
  }
  assert.throws(() => createPluginFiles(base), TypeError);
  assert.throws(() => createPluginFiles({ ...valid, hooks: [] }), TypeError);
  assert.throws(() => createPluginFiles({ ...valid, skills: [brief, brief] }), TypeError);
});

test("enforces the CLI case count, phrase and UTF-8 limits", () => {
  for (const contains of [undefined, [], [""], Array(2), ["🚢".repeat(262144)]]) {
    assert.throws(() => createPluginFiles({ ...base, skills: [{ ...brief, contains }] }), TypeError);
  }
  const skills = Array.from({ length: 1001 }, (_, index) => ({ ...brief, name: "s" + index }));
  assert.throws(() => createPluginFiles({ ...base, skills }), TypeError);
  assert.ok(createPluginFiles({ ...base, skills: skills.slice(0, 1000) }).get("plugin.eval.json"));
});
