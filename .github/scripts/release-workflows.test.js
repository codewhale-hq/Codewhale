#!/usr/bin/env node

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const { execFileSync } = require("node:child_process");

const repoRoot = path.resolve(__dirname, "..", "..");
const {
  allAssetNames,
  allReleaseAssetNames,
  BUNDLE_ASSET_NAMES,
  LEGACY_TUI_BRIDGE_ASSET_NAMES,
} = require(path.join(repoRoot, "npm", "codewhale", "scripts", "artifacts"));

function read(relativePath) {
  return fs.readFileSync(path.join(repoRoot, relativePath), "utf8");
}

function valuesForKey(source, key) {
  const expression = new RegExp(`^\\s+${key}:\\s+([^#\\s]+)\\s*$`, "gm");
  return [...source.matchAll(expression)].map((match) => match[1]);
}

function namedStep(source, name) {
  const marker = `      - name: ${name}\n`;
  const start = source.indexOf(marker);
  assert.notEqual(start, -1, `missing workflow step: ${name}`);
  const next = source.indexOf("\n      - ", start + marker.length);
  return source.slice(start, next === -1 ? source.length : next);
}

const ci = read(".github/workflows/ci.yml");
const ciSuite = read(".github/workflows/ci-test-suite.yml");
const nightly = read(".github/workflows/nightly.yml");
const candidate = read(".github/workflows/release-candidate.yml");
const artifacts = read(".github/workflows/release-artifacts.yml");
const release = read(".github/workflows/release.yml");
const parityWorkflow = read(".github/workflows/release-parity.yml");
const republish = read(".github/workflows/release-republish.yml");
const releaseDockerfile = read("packaging/docker/Dockerfile.release");
const cnb = read(".cnb.yml");
const cnbSync = read(".github/workflows/sync-cnb.yml");
const bundles = read("scripts/release/create-release-bundles.sh");
const archiveInstaller = read("scripts/release/install.sh");
const cliDispatcher = read("crates/cli/src/lib.rs");
const runbook = read("docs/RELEASE_RUNBOOK.md");

function jobBlock(source, job) {
  const match = source.match(new RegExp(`^  ${job}:\\n([\\s\\S]*?)(?=^  \\S|(?![\\s\\S]))`, "m"));
  assert.ok(match, `missing job: ${job}`);
  return match[1];
}

function jobIf(source, job) {
  const lines = jobBlock(source, job).split("\n");
  const at = lines.findIndex((line) => /^    if:/.test(line));
  assert.notEqual(at, -1, `${job} must declare an if`);
  const first = lines[at].replace(/^    if:\s*/, "");
  if (first !== ">-") return first.replace(/^'(.*)'$/, "$1");
  const folded = [];
  for (let i = at + 1; i < lines.length && /^      \S/.test(lines[i]); i += 1) folded.push(lines[i].trim());
  return folded.join(" ");
}

function evaluate(expression, context) {
  return Boolean(vm.runInNewContext(expression, context));
}

const contributionForm = read(".github/ISSUE_TEMPLATE/contribution.yml");
assert.match(contributionForm, /^labels: \[.*"contribution".*\]$/m);
assert.equal(
  jobIf(read(".github/workflows/spam-lockdown.yml"), "lockdown"),
  "${{ !contains(github.event.issue.labels.*.name, 'contribution') }}",
  "the spam workflow must exempt Contribution Issues before taking any action",
);

assert.match(
  namedStep(ciSuite, "Archive test binaries"),
  /cargo nextest archive --workspace --all-features --locked --profile ci/,
  "the suite must archive the same workspace, features and profile the old single run used",
);
assert.match(
  namedStep(ciSuite, "Build canonical executable for acceptance tests"),
  /sh scripts\/with-hermetic-test-home.sh cargo test --workspace --all-features --locked --no-run --test help_dispatch/,
  "Engine acceptance must build the canonical executable first, with the test build's features",
);
assert.match(
  namedStep(ciSuite, "Run doctests"),
  /cargo test --workspace --all-features --locked --doc/,
  "nextest does not run doctests; the suite must run them once per OS",
);
const shardRun = namedStep(ciSuite, "Run tests");
assert.match(shardRun, /--partition "slice:\$\{\{ matrix\.shard \}\}\/\$\{\{ inputs\.shards \}\}"/);
assert.match(shardRun, /-E "not \(\$NATIVE_FILTER\)"/, "every shard must exclude the native tests that shard 1 runs apart");
assert.match(namedStep(ciSuite, "Run native containment tests"), /-E "\$NATIVE_FILTER"/);
assert.match(ciSuite, /nextest-shard-count\.py check counts/, "the suite must prove the shards add up to the archive's list");
for (const name of ["Run tests", "Run native containment tests", "Run doctests"]) {
  const step = namedStep(ciSuite, name);
  assert.match(step, /shell: bash/, `${name} must invoke the POSIX helper on Windows too`);
}
assert.match(ciSuite, /RUST_MIN_STACK: '16777216'/);

for (const [workflow, job] of [[ci, "extension-host-runtimes"], [ci, "scoped-test"], [ciSuite, "shard"], [artifacts, "build"]]) {
  const versions = [...jobBlock(workflow, job).matchAll(/^ +bun-version: (.+)$/gm)].map((match) => match[1]);
  assert.deepEqual(
    versions,
    ["${{ runner.os == 'macOS' && runner.arch == 'ARM64' && '1.4.1' || '1.4.0' }}"],
    `${job} must use the same Apple silicon compiler fix during qualification and staging`,
  );
}

const receiptScript = read("scripts/ci/compiled-host-native-receipt.py");
const receiptNames = [
  receiptScript.match(/^COMPILED = "([^"]+)"$/m)[1],
  receiptScript.match(/^MEMORY = "([^"]+)"$/m)[1],
  ...[...receiptScript.match(/^WINDOWS = \[([\s\S]*?)^\]/m)[1].matchAll(/"([^"]+)"/g)].map((m) => m[1]),
];
const nativeFilter = ciSuite.match(/NATIVE_FILTER: >-\n([\s\S]*?)\n    steps:/)[1];
assert.deepEqual(
  [...nativeFilter.matchAll(/test\(=([^)]+)\)/g)].map((m) => m[1]).sort(),
  receiptNames.sort(),
  "NATIVE_FILTER must list exactly the tests scripts/ci/compiled-host-native-receipt.py requires",
);

const suiteCallers = {};
for (const job of ["test-ubuntu", "test-macos", "test-windows"]) {
  const block = jobBlock(ci, job);
  const os = block.match(/^      os: (\S+)$/m)[1];
  const withValue = (key, selfHosted) => {
    const raw = block.match(new RegExp(`^      ${key}: (.+)$`, "m"))[1];
    const expression = raw.match(/^\$\{\{ (.+) \}\}$/)?.[1];
    const context = { needs: { changes: { outputs: { macos_self_hosted: String(selfHosted) } } } };
    return expression ? vm.runInNewContext(expression, context) : raw.replace(/^'(.*)'$/, "$1");
  };
  for (const selfHosted of [false, true]) {
    const shards = Number(withValue("shards", selfHosted));
    const list = JSON.parse(withValue("shard_list", selfHosted));
    assert.deepEqual(list, Array.from({ length: shards }, (_, i) => i + 1), `${job} shard_list must be 1..shards`);
    if (!selfHosted) suiteCallers[os] = shards;
  }
  assert.match(block, /uses: \.\/\.github\/workflows\/ci-test-suite\.yml/);
  assert.equal(jobIf(ci, job), jobIf(ci, "test-ubuntu"), `${job} must share the suite condition`);
  if (job !== "test-macos") assert.doesNotMatch(block, /self_hosted/, `${job} must stay on hosted runners`);
}
assert.deepEqual(Object.keys(suiteCallers).sort(), ["macos-latest", "ubuntu-latest", "windows-latest"]);
assert.match(jobBlock(ci, "test-macos"), /^      self_hosted: \$\{\{ needs\.changes\.outputs\.macos_self_hosted == 'true' \}\}$/m);

const macosRunnerStep = namedStep(ci, "Choose the macOS suite runner").match(/        run: \|\n([\s\S]*)/)[1].replace(/^ {10}/gm, "");
for (const [event, repo, requested, variable, expected] of [
  ["pull_request", "codewhale-hq/Codewhale", "", "true", "false"],
  ["pull_request", "codewhale-hq/Codewhale", "self-hosted", "true", "false"],
  ["push", "codewhale-hq/Codewhale", "", "true", "false"],
  ["schedule", "codewhale-hq/Codewhale", "", "true", "false"],
  ["pull_request_target", "codewhale-hq/Codewhale", "self-hosted", "true", "false"],
  ["workflow_dispatch", "someone/Codewhale", "self-hosted", "true", "false"],
  ["workflow_dispatch", "codewhale-hq/Codewhale", "", "", "false"],
  ["workflow_dispatch", "codewhale-hq/Codewhale", "default", "false", "false"],
  ["workflow_dispatch", "codewhale-hq/Codewhale", "default", "true", "true"],
  ["workflow_dispatch", "codewhale-hq/Codewhale", "hosted", "true", "false"],
  ["workflow_dispatch", "codewhale-hq/Codewhale", "self-hosted", "false", "true"],
]) {
  const out = path.join(fs.mkdtempSync(path.join(require("node:os").tmpdir(), "cw-macos-runner-")), "out");
  execFileSync("bash", ["-c", macosRunnerStep], {
    env: { PATH: process.env.PATH, GITHUB_OUTPUT: out, EVENT_NAME: event, THIS_REPO: repo, REQUESTED: requested, SWITCH: variable },
  });
  assert.equal(fs.readFileSync(out, "utf8"), `self_hosted=${expected}\n`, `${event} ${repo} ${requested}/${variable}`);
}
for (const [file, source] of fs.readdirSync(path.join(repoRoot, ".github/workflows")).map((f) => [f, read(`.github/workflows/${f}`)])) {
  for (const [, value] of source.matchAll(/^[ \t]*runs-on:[ \t]*(.+)$/gm)) {
    if (!/self-hosted|codewhale-mac/.test(value)) continue;
    assert.ok(["ci-test-suite.yml", "release-artifacts.yml"].includes(file), `${file}: only the CI suite and the release build may name the self-hosted runner`);
    const gate = file === "ci-test-suite.yml"
      ? /^\$\{\{ inputs\.self_hosted && fromJSON\('\["self-hosted","macOS","ARM64","codewhale-mac"\]'\) \|\| /
      : /^\$\{\{ startsWith\(matrix\.os, 'macos-'\) && needs\.pin\.outputs\.macos_self_hosted == 'true' && fromJSON\('\["self-hosted","macOS","ARM64","codewhale-mac"\]'\) \|\| /;
    assert.match(value, gate, `${file}: the self-hosted label must be gated by its trusted-run decision`);
  }
}

const jobNames = (source, inputs) => [...source.matchAll(/^  [A-Za-z0-9_-]+:\n    name: (.+)$/gm)].map(([, name]) => {
  const expression = name.match(/^\$\{\{ (inputs\..+|\(inputs\..+) \}\}$/)?.[1];
  return expression ? vm.runInNewContext(expression, { inputs }) : name;
});
const requiredNames = (inputs) => [
  ...jobNames(ci, { crate: "", filter: "", workspace_test_mode: "nextest", ...inputs }),
  ...jobNames(ciSuite, {}),
].filter((name) => /^Test \(/.test(name) || name === "Lint");
assert.deepEqual(requiredNames({}), ["Lint", "Test (windows-latest)"], "a full run publishes each required check name once");
assert.deepEqual(requiredNames({ crate: "codewhale-tui" }), [], "GitHub counts a skipped required check as passed, so a scoped run must not publish its name");
assert.deepEqual(requiredNames({ filter: "test(x)" }), []);
assert.deepEqual(requiredNames({ workspace_test_mode: "shared-process-twice" }), ["Lint"], "a run without the Windows suite must not publish its required name");

const gates = ["safety-gate", "msrv", "test-ubuntu", "test-macos", "test-windows", "portable-boundaries", "npm-wrapper-smoke", "mobile-smoke"];
for (const job of gates) {
  const guard = jobIf(ci, job);
  const run = (scoped) =>
    evaluate(guard, {
      inputs: { workspace_test_mode: "nextest" },
      needs: { changes: { outputs: { scoped } } },
    });
  assert.equal(run("false"), true, `${job} must run on a full dispatch`);
  assert.equal(run("true"), false, `${job} must skip a scoped dispatch`);
}
for (const job of ["test-ubuntu", "test-macos", "test-windows"]) {
  assert.equal(
    evaluate(jobIf(ci, job), {
      inputs: { workspace_test_mode: "shared-process-twice" },
      needs: { changes: { outputs: { scoped: "false" } } },
    }),
    false,
    `${job} must yield to the shared-process qualification`,
  );
}
const sharedGuard = jobIf(ci, "test");
for (const [mode, scoped, expected] of [
  ["shared-process-twice", "false", true],
  ["nextest", "false", false],
  ["shared-process-twice", "true", false],
]) {
  assert.equal(
    evaluate(sharedGuard, {
      inputs: { workspace_test_mode: mode },
      needs: { changes: { outputs: { scoped } } },
    }),
    expected,
    `shared-process job: ${mode} scoped=${scoped}`,
  );
}
assert.equal(
  evaluate(jobIf(ci, "scoped-test"), { needs: { changes: { outputs: { scoped: "true" } } } }),
  true,
);
assert.equal(
  evaluate(jobIf(ci, "scoped-test"), { needs: { changes: { outputs: { scoped: "false" } } } }),
  false,
);
assert.match(ci, /^      expected_sha:\n        description: .*\n        required: true\n        type: string$/m, "expected_sha stays required");
for (const input of ["crate", "filter", "os"]) {
  assert.match(ci, new RegExp(`^      ${input}:\\n        description: .*\\n        required: false\\n`, "m"), `scoped dispatch input ${input}`);
}

const concurrency = ci.match(/^concurrency:\n  group: (.+)\n  cancel-in-progress: (.+)$/m);
assert.ok(concurrency, "ci.yml must declare its concurrency");
const strip = (value) => value.replace(/^\$\{\{ /, "").replace(/ \}\}$/, "");
const format = (template, ...args) => template.replace(/\{(\d)\}/g, (_, i) => args[Number(i)]);
const groupOf = (context) =>
  vm.runInNewContext(strip(concurrency[1]), { ...context, format });
const cancelOf = (context) => vm.runInNewContext(strip(concurrency[2]), context);
const dispatch = (ref, sha, inputs = {}) => ({
  github: { ref, sha, workflow: "CI", run_id: `run-${sha}` },
  inputs: { crate: "", filter: "", ...inputs },
});
assert.equal(groupOf(dispatch("refs/heads/ci/x", "a")), groupOf(dispatch("refs/heads/ci/x", "b")), "a new dispatch on the same ci branch shares its group");
assert.notEqual(groupOf(dispatch("refs/heads/ci/x", "a")), groupOf(dispatch("refs/heads/ci/y", "a")));
assert.equal(cancelOf(dispatch("refs/heads/ci/x", "a")), true);
assert.notEqual(groupOf(dispatch("refs/heads/main", "a")), groupOf(dispatch("refs/heads/main", "b")), "runs on main never share a group");
assert.equal(cancelOf(dispatch("refs/heads/main", "a")), false, "runs on main never cancel");
assert.notEqual(
  groupOf(dispatch("refs/heads/ci/x", "a", { crate: "codewhale-tui" })),
  groupOf(dispatch("refs/heads/ci/x", "a")),
  "a scoped dispatch never shares the full run's group",
);
assert.equal(cancelOf(dispatch("refs/heads/ci/x", "a", { filter: "test(x)" })), false, "a scoped dispatch cancels nothing");

for (const [name, source] of [["ci.yml", ci], ["ci-test-suite.yml", ciSuite]]) {
  assert.doesNotMatch(source, /pull_request_target/, `${name} must not use pull_request_target`);
  assert.doesNotMatch(source, /\$\{\{\s*secrets\./, `${name} must not read secrets`);
  assert.match(source, /^permissions:\n  contents: read\n/m, `${name} must keep read-only default permissions`);
  assert.doesNotMatch(source.replace(/^permissions:\n  contents: read\n/m, ""), /^\s+(?:contents|actions|id-token|pull-requests|packages):\s*write/m, `${name} must not grant write permissions`);
  for (const match of source.matchAll(/Swatinem\/rust-cache@[^\n]*\n(?:\s+(?:with|cache-bin):[^\n]*\n)*\s+save-if: ([^\n]+)/g)) {
    assert.match(match[1], /refs\/heads\/main|false/, `${name}: rust-cache must save only on main`);
  }
  assert.doesNotMatch(source, /actions\/cache(?:\/save)?@/, `${name} must not write caches outside rust-cache and sccache`);
}
const npmSmokeJob = ci.match(/^  npm-wrapper-smoke:\n([\s\S]*?)(?=^  \S)/m)?.[1];
assert.ok(npmSmokeJob, "CI must retain the npm-wrapper job");
assert.match(
  namedStep(npmSmokeJob, "Download the executable this run's suite built"),
  /name: native-engine-\$\{\{ matrix\.os \}\}\n\s+path: target\/release(?:\n|$)/,
  "the wrapper smoke must install the executable the suite built at this commit",
);
assert.match(
  namedStep(npmSmokeJob, "Smoke wrapper install and delegated entrypoints"),
  /\n\s+node scripts\/release\/npm-wrapper-smoke\.js/,
);
const npmSmokeSteps = npmSmokeJob.split(/(?=^      - )/m).slice(1);
const npmSmokeCases = [
  ["Ubuntu", "ubuntu-latest"],
  ["Windows", "windows-latest"],
];
for (const [name, source] of [["ci.yml", ci], ["ci-test-suite.yml", ciSuite]]) {
  const enabled = source.match(/SCCACHE_GHA_ENABLED=true/g) ?? [];
  const modes = source.match(/if \[ "\$\{GITHUB_REF\}" = refs\/heads\/main \]; then rw=READ_WRITE; else rw=READ_ONLY; fi\n(?:\s+\{\n\s+echo "SCCACHE_GHA_ENABLED=true"\n)?\s+echo "SCCACHE_GHA_RW_MODE=\$\{rw\}"/g) ?? [];
  assert.ok(enabled.length > 0, `${name} must enable sccache`);
  assert.equal(modes.length, enabled.length, `${name}: every sccache enable must be read-only off main`);
  assert.doesNotMatch(source, /sccache-action[^\n]*\n(?:[^\n]*\n){0,4}\s+if: [^\n]*github\.ref == 'refs\/heads\/main'/, `${name}: sccache must install on every run`);
}
for (const [label, os] of npmSmokeCases) {
  const context = {
    needs: { changes: { outputs: { scoped: "false" } } },
    github: { ref: "refs/heads/main" },
    matrix: { os },
  };
  for (const step of npmSmokeSteps) {
    const name = step.match(/^      - (?:name|uses): (.+)$/m)?.[1];
    const guard = step.match(/^        if: (.+)$/m)?.[1];
    assert.ok(name, "every wrapper step must have a name or uses");
    const expected = name !== "Install Linux system dependencies" || os === "ubuntu-latest";
    assert.equal(
      guard ? Boolean(vm.runInNewContext(guard, context)) : true,
      expected,
      `${label}: ${name} must ${expected ? "execute" : "stay skipped"}`,
    );
  }
}
assert.match(
  npmSmokeJob,
  /^        os: \[ubuntu-latest, windows-latest\]$/m,
  "a full dispatch runs the npm wrapper smoke on Ubuntu and Windows; the release artifacts cover macOS",
);

console.log(`Wrapper CI guards OK: ${npmSmokeCases.length} cases, ${npmSmokeSteps.length} steps each.`);

assert.match(ci, /^  workflow_dispatch:\n    inputs:\n      expected_sha:/m);
const dispatchCheck = namedStep(ci, "Check the dispatched commit");
assert.match(dispatchCheck, /#EXPECTED_SHA.*-ne 40/s);
assert.match(dispatchCheck, /actual.*EXPECTED_SHA/s);
assert.doesNotMatch(ci, /github\.event_name ==|outputs\.heavy|outputs\.trusted/, "ci.yml runs only on dispatch and keeps no event or change-classification branches");
const nightlyTooling = read("scripts/release/nightly.py");
const nightlyPlatforms = [...nightlyTooling.matchAll(/^    "([a-z]+-[a-z0-9]+)": \("([^"]+)", "([^"]+)"\),$/gm)].map((m) => m.slice(1));
assert.equal(nightlyPlatforms.length, 6);
const nightlyBuild = jobBlock(nightly, "build");
assert.deepEqual(
  valuesForKey(nightlyBuild, "platform").map((platform, i) => [platform, valuesForKey(nightlyBuild, "target")[i], valuesForKey(nightlyBuild, "artifact")[i]]),
  nightlyPlatforms,
  "nightly.yml must build exactly the platforms nightly.py requires",
);
for (const [platform, target] of nightlyPlatforms) {
  assert.ok(artifacts.includes(`            target: ${target}\n            platform: ${platform}\n`), `${platform} nightlies must use the stable release target`);
}
const nightlyTriggers = nightly.match(/^on:\n([\s\S]*?)^\S/m)[1];
assert.deepEqual([...nightlyTriggers.matchAll(/^  (\w+):/gm)].map((m) => m[1]), ["schedule", "workflow_dispatch"]);
assert.match(nightlyTriggers, /^    - cron: '0 6 \* \* \*'$/m);
const nightlyStarts = (event_name, repository, NIGHTLY_SCHEDULE) =>
  evaluate(jobIf(nightly, "plan"), { github: { event_name, repository }, vars: { NIGHTLY_SCHEDULE } });
assert.equal(nightlyStarts("schedule", "codewhale-hq/Codewhale", undefined), false, "the schedule is off until the variable turns it on");
assert.equal(nightlyStarts("schedule", "someone/fork", "enabled"), false);
assert.equal(nightlyStarts("schedule", "codewhale-hq/Codewhale", "enabled"), true);
assert.equal(nightlyStarts("workflow_dispatch", "someone/fork", undefined), true);
assert.match(nightly, /^permissions:\n  contents: read\n\n/m);
assert.match(nightly, /^concurrency:\n  group: nightly-\$\{\{ github\.sha \}\}\n  cancel-in-progress: false\n/m);
const nightlyPublish = jobBlock(nightly, "publish");
assert.doesNotMatch(nightly.replace(nightlyPublish, ""), /:\s*write\b|\bgh release\b/, "only the publish job can write or touch releases");
assert.doesNotMatch(nightly, /secrets\.|git push|git tag|npm publish|cargo publish|docker push|sign-release-manifest/, "nightlies use no secret and no stable channel");
assert.deepEqual(nightlyPublish.match(/^\s+[a-z-]+: write$/gm).map((line) => line.trim()), ["contents: write"]);
assert.match(nightlyPublish, /^    needs: \[plan, assemble, acceptance\]$/m);
assert.equal(jobIf(nightly, "publish"), "needs.plan.outputs.channel == 'publish' && github.ref == 'refs/heads/main'");
assert.match(nightlyPublish, /nightly\.py publish-plan --dir nightly --accepted "\$\{RUN_URL\}" \\\n\s+--allow-unsigned --command-file publish\.sh/);
assert.match(nightlyPublish, /nightly\.py prune --releases releases\.json --keep 14 > prune\.sh/);
const channel = nightly.match(/^          NIGHTLY_CHANNEL: \$\{\{ (.*) \}\}$/m)[1];
const channelFor = ({ event_name = "schedule", ref = "refs/heads/main", repository = "codewhale-hq/Codewhale", variable = "unsigned", publish = false }) =>
  vm.runInNewContext(channel, { github: { event_name, ref, repository }, vars: { NIGHTLY_PUBLISH: variable }, inputs: { publish } });
assert.equal(channelFor({}), "publish");
assert.equal(channelFor({ event_name: "workflow_dispatch", publish: true }), "publish");
for (const off of [{ variable: "" }, { variable: "enabled" }, { ref: "refs/heads/ci/x" }, { repository: "someone/fork" }, { event_name: "workflow_dispatch" }]) {
  assert.equal(channelFor(off), "artifact", JSON.stringify(off));
}
assert.equal(
  (nightly.match(/uses: actions\/checkout@/g) || []).length,
  (nightly.match(/persist-credentials: false/g) || []).length,
  "every nightly checkout must drop its credentials",
);
assert.match(nightly, /cargo build --release --locked --target \$\{\{ matrix\.target \}\} -p codewhale-cli/);
assert.match(nightlyBuild, /^      CODEWHALE_BUILD_SHA: \$\{\{ needs\.plan\.outputs\.sha \}\}\n      CODEWHALE_NIGHTLY_VERSION: \$\{\{ needs\.plan\.outputs\.version \}\}$/m);
for (const job of ["build", "assemble", "acceptance"]) {
  assert.match(jobBlock(nightly, job), /^          ref: \$\{\{ needs\.plan\.outputs\.sha \}\}$/m, `${job} must check out the chosen commit`);
}
assert.match(read("crates/build-support/src/lib.rs"), /NIGHTLY_VERSION_ENV: &str = "CODEWHALE_NIGHTLY_VERSION"/);
assert.match(read("crates/release/src/install.rs"), /option_env!\("CODEWHALE_NIGHTLY_VERSION"\)/);
assert.equal(jobIf(nightly, "build"), "needs.plan.outputs.build == 'true'");
assert.match(namedStep(nightly, "Choose the commit that needs a nightly"), /nightly-decide\.sh "\$\{GITHUB_REPOSITORY\}" "\$\{GITHUB_SHA\}"/);
const nightlyMusl = namedStep(nightly, "Install the Linux musl toolchain");
assert.match(nightlyMusl, /if: endsWith\(matrix\.target, '-unknown-linux-musl'\)/);
assert.match(nightlyMusl, /apt-get install -y binutils musl-tools/);
assert.match(namedStep(nightly, "Verify static Linux binary"), /readelf -l "\$\{bin_path\}" \| grep -Fq 'INTERP'/);
const nightlyIdentity = namedStep(nightly, "Check the build identity on matching native runners");
assert.match(nightlyIdentity, /startsWith\(matrix\.target, 'x86_64-'\).*runner\.arch == 'X64'/s);
assert.match(nightlyIdentity, /startsWith\(matrix\.target, 'aarch64-'\).*runner\.arch == 'ARM64'/s);
assert.match(nightlyIdentity, /codewhale \$\{CODEWHALE_NIGHTLY_VERSION\} \(\$\{CODEWHALE_BUILD_SHA::12\}\)/);
assert.match(namedStep(nightly, "Require every platform"), /if \[\[ "\$\{BUILD_RESULT\}" != "success" \]\]; then[\s\S]*Re-run failed jobs[\s\S]*exit 1/);
assert.match(jobBlock(nightly, "acceptance"), /^        os: \[ubuntu-latest, macos-latest, windows-latest\]$/m);
assert.match(jobBlock(nightly, "assemble"), /retention-days: 14/);
assert.ok(ci.includes("scripts/release/nightly.test.py\n"), "ci.yml must run the nightly tooling tests");

assert.match(candidate, /^  workflow_dispatch:\n    inputs:\n      expected_sha:/m);
assert.doesNotMatch(candidate, /^  (push|pull_request|schedule):/m);
assert.match(candidate, /uses: \.\/\.github\/workflows\/release-artifacts\.yml/);
assert.match(candidate, /source_sha: \$\{\{ needs\.resolve\.outputs\.sha \}\}/);
assert.match(candidate, /^  web:\n/m);
assert.doesNotMatch(
  candidate,
  /ref: \$\{\{ needs\.resolve\.outputs\.sha \}\}/,
  "candidate jobs must checkout GITHUB_SHA, not interpolate the dispatch SHA into ref",
);
assert.match(candidate, /cache-dependency-path: web\/package-lock\.json/);
assert.match(candidate, /package-manager-cache: false/);
assert.match(candidate, /working-directory: web/);
for (const workflow of [candidate, read(".github/workflows/web.yml")]) {
  for (const command of ["npm ci", "npm test", "npm run check"]) {
    assert.ok(workflow.includes(`run: ${command}\n`), `missing web gate: ${command}`);
  }
}
// Both workflows use this gate. Preserve every check and its order: checking
// committed facts after prebuild could silently repair drift before testing it.
assert.deepEqual(JSON.parse(read("web/package.json")).scripts.check.split(" && "), [
  "npm run check:facts",
  "npm run check:latest-release",
  "npm run prebuild",
  "npm run check:docs",
  "npm run check:tokens",
  "npm run lint",
  "tsc --noEmit",
  "npm run build",
]);
assert.match(candidate, /^    needs: \[resolve, web\]$/m);
assert.match(candidate, /needs\.web\.result == 'success'/);

for (const [label, workflow] of [
  ["release candidate", candidate],
  ["shared artifact", artifacts],
]) {
  for (const forbidden of [
    /contents:\s*write/,
    /packages:\s*write/,
    /softprops\/action-gh-release/,
    /docker\/login-action/,
    /docker\/build-push-action/,
    /\bgh release\b/,
    /\bnpm publish\b/,
    /\bcargo publish\b/,
    /\bgit push\b/,
  ]) {
    assert.doesNotMatch(workflow, forbidden, `${label} workflow contains publication capability`);
  }
}

for (const [label, workflow] of [
  ["release candidate", candidate],
  ["shared artifact", artifacts],
  ["public release", release],
  ["release republish", republish],
  ["nightly", nightly],
]) {
  const remoteActions = [...workflow.matchAll(/^\s+(?:-\s+)?uses:\s+([^@\s]+)@([^#\s]+)/gm)]
    .map((match) => ({ action: match[1], ref: match[2] }))
    .filter(({ action }) => !action.startsWith("./"));
  assert.ok(remoteActions.length > 0, `${label} workflow must exercise pinned actions`);
  for (const { action, ref } of remoteActions) {
    assert.match(
      ref,
      /^[0-9a-f]{40}$/,
      `${label} action ${action} must use an audited full commit SHA`,
    );
  }
}

const republishHomebrewJob = republish.match(/\n  homebrew:\n([\s\S]*)$/);
assert.ok(republishHomebrewJob, "republish must retain a Homebrew recovery job");
const republishHomebrewCheckout = namedStep(
  republishHomebrewJob[0],
  "Checkout release infrastructure",
);
assert.match(
  republishHomebrewCheckout,
  /ref: \$\{\{ github\.event\.repository\.default_branch \}\}/,
  "Homebrew recovery must use the repaired default-branch infrastructure",
);
assert.doesNotMatch(
  republishHomebrewCheckout,
  /needs\.resolve\.outputs\.sha/,
  "Homebrew recovery must not resurrect release-tag infrastructure",
);
assert.match(republishHomebrewJob[0], /gh release download "\$\{\{ needs\.resolve\.outputs\.tag \}\}"/);
assert.match(republishHomebrewJob[0], /MANIFEST: \/tmp\/codewhale-artifacts-sha256\.txt/);

assert.match(artifacts, /^  workflow_call:/m);
assert.match(artifacts, /^permissions:\n  contents: read$/m);
const expectedTargets = [
  "x86_64-unknown-linux-musl",
  "aarch64-unknown-linux-musl",
  "aarch64-linux-android",
  "aarch64-unknown-linux-ohos",
  "x86_64-apple-darwin",
  "aarch64-apple-darwin",
  "x86_64-pc-windows-msvc",
  "aarch64-pc-windows-msvc",
].sort();
assert.deepEqual([...new Set(valuesForKey(artifacts, "target"))].sort(), expectedTargets);

const releaseMuslBuild = namedStep(artifacts, "Build static Linux binaries (musl)");
assert.match(releaseMuslBuild, /endsWith\(matrix\.target, '-unknown-linux-musl'\)/);
assert.match(releaseMuslBuild, /apt-get install -y binutils musl-tools/);
assert.match(releaseMuslBuild, /rustup target add \$\{\{ matrix\.target \}\}/);
assert.match(
  releaseMuslBuild,
  /cargo build --profile dist --locked --target \$\{\{ matrix\.target \}\} -p codewhale-cli/,
);
const releaseStaticSmoke = namedStep(
  artifacts,
  "Verify static Linux binaries and launch on matching native runners",
);
assert.match(releaseStaticSmoke, /endsWith\(matrix\.target, '-unknown-linux-musl'\)/);
assert.match(
  releaseStaticSmoke,
  /startsWith\(matrix\.target, 'aarch64-'\) && runner\.arch == 'ARM64'/,
);
assert.match(releaseStaticSmoke, /readelf -l "\$\{bin_path\}"/);
assert.match(releaseStaticSmoke, /grep -Fq 'INTERP'/);
assert.match(releaseStaticSmoke, /"\$\{bin_path\}" --version/);

const builtAssetNames = [
  ...valuesForKey(artifacts, "cli_artifact"),
  ...valuesForKey(artifacts, "shim_artifact"),
  ...valuesForKey(artifacts, "compat_tui_artifact"),
];
assert.equal(builtAssetNames.length, 24);
assert.deepEqual(
  [...new Set(builtAssetNames)].sort(),
  [
    ...allAssetNames().filter((name) => name !== "codewhale.bat"),
    ...LEGACY_TUI_BRIDGE_ASSET_NAMES,
  ].sort(),
);
assert.match(
  artifacts,
  /stage_binary "\$\{\{ matrix\.cli_binary \}\}" "\$\{\{ matrix\.compat_tui_artifact \}\}"/,
  "legacy TUI bridge assets must be staged from the one compiled codewhale binary",
);
const bundleInvocations = [...bundles.matchAll(
  /^bundle (\S+) \\\n\s+\S+ \S+ (tar\.gz|zip) (""|portable)$/gm,
)].map((match) => {
  const variant = match[3] === "portable" ? "-portable" : "";
  return `codewhale-${match[1]}${variant}.${match[2]}`;
});
assert.deepEqual(bundleInvocations.sort(), [...BUNDLE_ASSET_NAMES].sort());
assert.match(artifacts, /aarch64-pc-windows-msvc/);
assert.match(artifacts, /aarch64-linux-android/);
const androidLayout = namedStep(artifacts, "Check Android arm64 ELF layout");
assert.match(androidLayout, /if: matrix\.target == 'aarch64-linux-android'/);
assert.ok(artifacts.indexOf(androidLayout) < artifacts.indexOf("      - name: Materialize codew command alias"));
const layoutScript = androidLayout.split("        run: |\n")[1].replace(/^ {10}/gm, "");
function checkAndroidLayout(report) {
  execFileSync("bash", ["-c", "readelf() { cat; }\n" + layoutScript], {
    env: { ...process.env, BINARY: "codewhale" },
    input: report,
    stdio: "pipe",
  });
}
const androidElf = [
  "Machine: AArch64",
  "[Requesting program interpreter: /system/bin/linker64]",
  "LOAD 0x000000 0x000000 0x000000 0x0220 0x0220 R 0x4000",
  "LOAD 0x0245e0 0x0285e0 0x0285e0 0x4200 0x4200 R E 0x4000",
].join("\n");
checkAndroidLayout(androidElf);
for (const invalid of [
  androidElf.replaceAll("LOAD", "NOTE"),
  androidElf.replace("AArch64", "X86-64"),
  androidElf.replace("/system/bin/linker64", "/lib/ld-linux-aarch64.so.1"),
  androidElf.replace("0x0285e0", "0x0255e0"),
  androidElf.replace("R E 0x4000", "R E 0x1000"),
  androidElf.replace("R E 0x4000", "R E 0x6000"),
]) {
  assert.throws(() => checkAndroidLayout(invalid), "Android layout check must reject " + invalid);
}
// HarmonyOS bytes cannot be shipped unsigned: the device refuses to execute an
// unsigned ELF, so the leg must self-sign and prove the signature before
// staging. Assert the order too — signing after staging would publish the
// unsigned copy.
assert.match(artifacts, /aarch64-unknown-linux-ohos/);
const ohosSdk = namedStep(artifacts, "Install OpenHarmony native SDK");
assert.match(ohosSdk, /components: 'native;toolchains'/, "the SDK must include the binary signer");
assert.match(ohosSdk, /cache: false/, "a release must download the SDK, not publish a new cache entry");
// A step header glued onto the previous line because a `run:` block lost its
// trailing newline parses as valid YAML (the header becomes script text) and
// silently drops the step. Every `- name:` in these workflows must start its
// own line.
for (const [file, source] of [
  ["release-artifacts.yml", artifacts],
  ["release.yml", release],
  ["nightly.yml", nightly],
]) {
  for (const match of source.matchAll(/- name:/g)) {
    const lineStart = source.lastIndexOf("\n", match.index) + 1;
    assert.match(
      source.slice(lineStart, match.index),
      /^\s*$/,
      `${file}: a step header must start its own line, not follow other content`,
    );
  }
}

const ohosBuild = namedStep(artifacts, "Cross-compile and code-sign the OpenHarmony binary");
assert.match(ohosBuild, /matrix\.platform == 'ohos-arm64'/);
assert.match(ohosBuild, /binary-sign-tool\.jar/);
assert.match(ohosBuild, /-selfSign 1/);
assert.match(ohosBuild, /code signature is self-sign/);
assert.match(ohosBuild, /scripts\/ohos\/ohos-env\.sh/);
assert.ok(
  ohosBuild.indexOf("codesign") === -1 ||
    ohosBuild.indexOf("binary-sign-tool.jar") < ohosBuild.indexOf("display-sign"),
  "the signature must be applied before it is verified",
);
assert.match(artifacts, /codew-windows-arm64\.exe/);
assert.match(artifacts, /CodeWhaleSetup\.exe/);
assert.match(artifacts, /assemble-release-assets\.js --verify release-assets/);
assert.match(artifacts, /CODEWHALE_SMOKE_ASSETS_DIR/);
assert.match(artifacts, /^  pin:\n/m);
assert.match(artifacts, /Require source_sha equals github\.sha/);
assert.doesNotMatch(
  artifacts,
  /ref: \$\{\{ inputs\.source_sha \}\}/,
  "artifact jobs must checkout GITHUB_SHA, not interpolate the caller SHA into ref",
);
assert.match(artifacts, /prefix-key: v1-\$\{\{ runner\.os \}\}-\$\{\{ runner\.arch \}\}-stable/);
assert.equal(
  (artifacts.match(/package-manager-cache: false/g) || []).length,
  2,
  "assemble and smoke must disable setup-node's implicit npm cache",
);
const bundleStep = namedStep(artifacts, "Create and checksum platform archives");
assert.match(bundleStep, /SOURCE_SHA: \$\{\{ github\.sha \}\}/);
assert.match(bundleStep, /git show -s --format=%ct "\$\{SOURCE_SHA\}"/);
assert.match(
  bundleStep,
  /SOURCE_DATE_EPOCH="\$\{source_date_epoch\}"[\s\\]+bash scripts\/release\/create-release-bundles\.sh artifacts bundles/,
);
assert.doesNotMatch(bundleStep, /inputs\.source_sha/);
assert.doesNotMatch(bundleStep, /\bdate\b/, "bundle timestamps must come from the pinned source commit, not wall-clock time");

const rustCacheBlocks = [...artifacts.matchAll(/uses: Swatinem\/rust-cache@[\s\S]*?(?=\n      - )/g)].map(
  (match) => match[0],
);
assert.ok(rustCacheBlocks.length >= 1, "shared artifact workflow must pin rust-cache");
for (const block of rustCacheBlocks) {
  assert.doesNotMatch(block, /github\.(event|ref|sha)|inputs\./);
}

// One parity gate, called by the release candidate and the public release,
// and the release refuses a tag without a green RC receipt for its exact SHA.
// The release gate must lint at least as strictly as the merge gate.
function clippyAllows(source, label) {
  const command = source.match(/cargo clippy --workspace --all-targets --all-features --locked -- \\\n([\s\S]*?)\n(?! +-)/)?.[1];
  assert.ok(command, `${label} must run workspace all-targets clippy`);
  return [...command.matchAll(/-A (clippy::\w+)/g)].map((match) => match[1]).sort();
}
assert.deepEqual(
  clippyAllows(parityWorkflow, "release-parity.yml"),
  clippyAllows(ci, "ci.yml"),
  "release-parity.yml clippy allowances must match ci.yml",
);
const parity = parityWorkflow.match(/\n  parity:\n([\s\S]*)$/);
assert.ok(parity, "release-parity.yml must define the parity job");
assert.match(parityWorkflow, /^on:\n  workflow_call:\n/m, "parity must be a reusable workflow");
for (const [name, source] of [["release.yml", release], ["release-candidate.yml", candidate]]) {
  const caller = source.match(/\n  parity:\n([\s\S]*?)\n\n/);
  assert.ok(caller, `${name} must run the parity job`);
  assert.match(caller[1], /name: Parity\n/, `${name}: the RC receipt check matches the "Parity" job name`);
  assert.match(caller[1], /uses: \.\/\.github\/workflows\/release-parity\.yml/, `${name} must call the shared parity gate`);
}
assert.match(
  namedStep(release, "Require a green release-candidate receipt for this exact SHA"),
  /require-rc-receipt\.sh "\$\{GITHUB_REPOSITORY\}" "\$\{SHA\}"/,
);
assert.match(
  namedStep(release, "Require a green full CI receipt for this exact SHA"),
  /require-full-ci-receipt\.sh "\$\{GITHUB_REPOSITORY\}" "\$\{SHA\}"/,
);
assert.match(release, /^  resolve:\n(?:.*\n)*?      actions: read\n/m, "resolve needs actions: read for the RC receipt");
assert.doesNotMatch(
  parity[1],
  /ref: \$\{\{ needs\.resolve\.outputs\.sha \}\}/,
  "parity must checkout GITHUB_SHA after resolve, not interpolate the tag SHA into ref",
);
const parityReceipt = namedStep(parity[1], "Look for a green full CI run of this exact commit");
assert.match(parityReceipt, /require-full-ci-receipt\.sh "\$\{GITHUB_REPOSITORY\}" "\$\{GITHUB_SHA\}"/);
const parityReused = ["Format check", "Clippy", "Build headroom", "Build canonical executable for acceptance tests", "Workspace tests", "Workspace doctests"];
for (const [, name] of parity[1].matchAll(/^      - name: (.+)$/gm)) {
  const guarded = /^        if: steps\.receipt\.outputs\.verified != 'true'$/m.test(namedStep(parity[1], name));
  assert.equal(guarded, parityReused.includes(name), `release parity: ${name} must ${parityReused.includes(name) ? "yield to a full CI receipt" : "always run"}`);
}
const parityReceiptScript = parityReceipt.split("        run: |\n")[1].replace(/^ {10}/gm, "");
for (const [exit, expected] of [[0, "verified=true\n"], [1, "verified=false\n"]]) {
  const dir = fs.mkdtempSync(path.join(require("node:os").tmpdir(), "cw-parity-receipt-"));
  fs.mkdirSync(path.join(dir, "scripts/release"), { recursive: true });
  fs.writeFileSync(path.join(dir, "scripts/release/require-full-ci-receipt.sh"), `echo receipt\nexit ${exit}\n`);
  execFileSync("bash", ["-c", parityReceiptScript], {
    cwd: dir,
    env: { PATH: process.env.PATH, GITHUB_REPOSITORY: "o/r", GITHUB_SHA: "a", GITHUB_OUTPUT: path.join(dir, "out"), GITHUB_STEP_SUMMARY: path.join(dir, "summary") },
  });
  assert.equal(fs.readFileSync(path.join(dir, "out"), "utf8"), expected);
}
for (const [name, source] of [["release.yml", release], ["release-candidate.yml", candidate]]) {
  assert.match(jobBlock(source, "parity"), /^    permissions:\n      contents: read\n      actions: read$/m, `${name}: parity reads the full CI receipt`);
}
assert.match(parity[1], /prefix-key: v1-\$\{\{ runner\.os \}\}-\$\{\{ runner\.arch \}\}-stable/);
const parityRustCache = [...parity[1].matchAll(/uses: Swatinem\/rust-cache@[\s\S]*?(?=\n      - )/g)].map(
  (match) => match[0],
);
assert.equal(parityRustCache.length, 1, "parity must pin exactly one rust-cache");
assert.doesNotMatch(parityRustCache[0], /github\.(event|ref|sha)|inputs\./);

assert.equal(allReleaseAssetNames().length, 38);
assert.match(release, /^  artifacts:\n/m);
assert.match(release, /uses: \.\/\.github\/workflows\/release-artifacts\.yml/);
assert.doesNotMatch(release, /^  (build|bundle|windows-installer):/m);
assert.match(release, /name: codewhale-release-assets\n\s+path: artifacts/);
assert.match(release, /files: artifacts\/\*/);
assert.equal(
  (release.match(/ensure-release-assets-absent\.js/g) || []).length,
  2,
  "public release must refuse existing assets before work and immediately before upload",
);
assert.match(release, /overwrite_files:\s*false/);
assert.match(release, /fail_on_unmatched_files:\s*true/);
// Assets land in a draft; the whole verified set becomes public at once, and
// derived channels (the tagged container manifest) follow the canonical release.
assert.match(release, /files: artifacts\/\*\n\s+draft: true\n/);
const draftVerifyStep = namedStep(release, "Verify the draft's exact asset set, then publish it at once");
assert.match(
  draftVerifyStep,
  /verify-release-inventory\.js \\\n\s+--draft --asset-dir artifacts --publish/,
);
assert.match(
  draftVerifyStep,
  /--verify-signature-bin artifacts\/codewhale-linux-x64/,
);
assert.match(
  namedStep(artifacts, "Sign the checksum manifest when the release key is configured"),
  /release-assets\/codewhale-linux-x64 update \\\n\s+--verify-manifest release-assets\/codewhale-artifacts-sha256\.txt \\\n\s+--signature release-assets\/codewhale-artifacts-sha256\.txt\.sig \\\n\s+--release-version "\$\{VERSION\}"/,
);
const releaseJob = release.match(/\n  release:\n([\s\S]*?)\n  npm:\n/);
assert.ok(releaseJob, "public release must retain its release job");
assert.match(releaseJob[1], /^    needs: \[artifacts, docker-build, resolve\]$/m);
const dockerJob = release.match(/\n  docker:\n([\s\S]*?)\n  release:\n/);
assert.ok(dockerJob, "public release must retain its container manifest job");
assert.match(dockerJob[1], /^    needs: \[docker-build, release, resolve\]$/m);
assert.match(dockerJob[1], /needs\.release\.result == 'success'/);
const cnbJob = release.match(/\n  cnb:\n([\s\S]*?)\n  npm:\n/);
assert.ok(cnbJob, "CNB tag publication must follow the canonical release");
assert.match(cnbJob[1], /^    needs: \[release, resolve\]$/m);
assert.match(cnbJob[1], /needs\.release\.result == 'success'/);
assert.match(cnbJob[1], /uses: \.\/\.github\/workflows\/sync-cnb\.yml/);
assert.doesNotMatch(cnbSync, /^\s+tags:/m, "a tag push alone must not start CNB publication");
assert.match(cnbSync, /^  workflow_call:/m);
const cnbPush = namedStep(cnbSync, "Push triggering ref to CNB");
const cnbPublicGate = cnbPush.indexOf("node scripts/release/verify-release-inventory.js --manifest");
const cnbTagPush = cnbPush.indexOf('scripts/release/mirror-push.sh cnb "tag ${TAG}"');
assert.ok(cnbPublicGate >= 0 && cnbTagPush > cnbPublicGate,
  "manual and called tag mirrors must verify the published inventory before pushing");
assert.match(cnbPush, /verify-remote-tag\.sh/);
assert.doesNotMatch(cnbPush, /\+refs\/tags\//, "published mirror tags must not be rewritten");
assert.match(
  namedStep(republish, "Require a complete published release"),
  /verify-release-inventory\.js --manifest/,
);

assert.match(release, /^  docker-build:\n/m);
assert.match(release, /^  docker:\n/m);
assert.match(release, /runner: ubuntu-latest\n\s+platform: linux\/amd64/);
assert.match(release, /runner: ubuntu-24\.04-arm\n\s+platform: linux\/arm64/);
assert.match(release, /cli_artifact: codewhale-linux-x64/);
assert.match(release, /cli_artifact: codewhale-linux-arm64/);
assert.match(release, /shim_artifact: codew-linux-x64/);
assert.match(release, /shim_artifact: codew-linux-arm64/);
assert.doesNotMatch(
  release,
  /docker\/setup-qemu-action/,
  "public container publication must not funnel both architectures through QEMU",
);
const releaseDockerBytes = namedStep(release, "Verify native release bytes");
assert.match(releaseDockerBytes, /CLI_ARTIFACT: \$\{\{ matrix\.cli_artifact \}\}/);
assert.match(releaseDockerBytes, /SHIM_ARTIFACT: \$\{\{ matrix\.shim_artifact \}\}/);
assert.match(
  releaseDockerBytes,
  /mv -- "docker-context\/bin\/\$\{CLI_ARTIFACT\}" docker-context\/bin\/codewhale/,
);
assert.match(
  releaseDockerBytes,
  /mv -- "docker-context\/bin\/\$\{SHIM_ARTIFACT\}" docker-context\/bin\/codew/,
);
assert.match(releaseDockerBytes, /cmp docker-context\/bin\/codewhale docker-context\/bin\/codew/);
const releaseDockerBuild = namedStep(release, "Assemble and push native image by digest");
assert.match(releaseDockerBuild, /context: docker-context/);
assert.match(releaseDockerBuild, /file: infra\/packaging\/docker\/Dockerfile\.release/);
assert.match(releaseDockerBuild, /platforms: \$\{\{ matrix\.platform \}\}/);
assert.match(releaseDockerBuild, /provenance: mode=max/);
assert.match(releaseDockerBuild, /sbom: true/);
assert.match(releaseDockerBuild, /push-by-digest=true/);
const releaseDockerManifest = namedStep(release, "Publish multi-architecture manifest");
assert.match(releaseDockerManifest, /Expected exactly two native image digests/);
assert.match(releaseDockerManifest, /docker buildx imagetools create/);
const releaseDockerSmoke = namedStep(release, "Verify and smoke published container");
assert.match(releaseDockerSmoke, /linux\/amd64/);
assert.match(releaseDockerSmoke, /linux\/arm64/);
assert.match(releaseDockerSmoke, /--entrypoint codewhale/);
assert.match(releaseDockerSmoke, /--entrypoint codew/);

const npmJob = release.match(/\n  npm:\n([\s\S]*?)\n  crates:\n/);
assert.ok(npmJob, "public release must retain a dedicated npm publication job");
assert.match(npmJob[1], /^    needs: \[release, resolve\]$/m);
assert.match(npmJob[1], /needs\.release\.result == 'success'/);
assert.match(npmJob[1], /^      contents: read$/m);
assert.match(npmJob[1], /^      id-token: write$/m);
assert.match(npmJob[1], /ref: \$\{\{ needs\.resolve\.outputs\.sha \}\}/);
assert.match(npmJob[1], /fetch-depth: 0/);
assert.match(npmJob[1], /node-version: 24/);
assert.match(npmJob[1], /registry-url: https:\/\/registry\.npmjs\.org/);
assert.match(npmJob[1], /package-manager-cache: false/);
assert.match(npmJob[1], /npm install --global npm@12\.0\.2/);
const npmTagGate = namedStep(release, "Revalidate release tag before npm publish");
const npmAssetGate = namedStep(release, "Revalidate public release assets");
const npmCheckoutGate = namedStep(release, "Require clean release tag checkout before packing npm payload");
const npmPackVerify = namedStep(release, "Pack and verify exact npm release payload");
const npmPublish = namedStep(release, "Publish npm wrapper with trusted publishing");
assert.match(npmTagGate, /verify-remote-tag\.sh/);
assert.match(npmAssetGate, /verify-release-assets\.sh/);
assert.match(npmAssetGate, /GH_TOKEN: \$\{\{ github\.token \}\}/);
assert.match(npmCheckoutGate, /require-release-tag-checkout\.sh/);
assert.match(npmPackVerify, /npm-wrapper-smoke\.js \\\n\s+--pack-and-verify/);
assert.match(npmPackVerify, /--write-tarball-path "\$\{RUNNER_TEMP\}\/npm-tarball\.txt"/);
assert.match(npmPublish, /working-directory: npm\/codewhale/);
assert.match(npmPublish, /GH_TOKEN: \$\{\{ github\.token \}\}/);
assert.match(npmPublish, /npm publish "\$\{tarball\}" --access public/);
assert.doesNotMatch(npmJob[1], /NPM_TOKEN|NODE_AUTH_TOKEN|secrets\./);
assert.ok(
  release.indexOf("Revalidate public release assets") <
    release.indexOf("Require clean release tag checkout before packing npm payload") &&
    release.indexOf("Require clean release tag checkout before packing npm payload") <
      release.indexOf("Pack and verify exact npm release payload") &&
    release.indexOf("Pack and verify exact npm release payload") <
      release.indexOf("Publish npm wrapper with trusted publishing"),
  "npm publication must follow the public exact-asset gate, clean tag checkout, and exact packed-tarball verification",
);

const cratesJob = jobBlock(release, "crates");
assert.match(cratesJob, /^    environment: release$/m, "crates.io publication must wait for the protected release environment");
assert.match(cratesJob, /^    needs: \[npm, release, resolve\]$/m);
assert.match(cratesJob, /^    permissions:\n      contents: read\n    env:/m, "crates.io publication needs only contents: read");
assert.doesNotMatch(cratesJob, /id-token|contents: write|actions: write/);
assert.equal(jobTimeout(release, "crates"), 360);
assert.match(cratesJob, /^    concurrency:\n      group: crates-io-\$\{\{ needs\.resolve\.outputs\.tag \}\}\n      cancel-in-progress: false$/m);
assert.match(cratesJob, /persist-credentials: false/);
assert.doesNotMatch(cratesJob, /uses: (?:Swatinem\/rust-cache|mozilla-actions\/sccache-action)|RUSTC_WRAPPER/, "the token-holding job must not restore shared build caches");
assert.doesNotMatch(cratesJob, /set -x/);
const cratesGuard = jobIf(release, "crates").replace(/^\$\{\{\s*(.*?)\s*\}\}$/, "$1");
const cratesRuns = ({ repo = "codewhale-hq/Codewhale", ref = "refs/tags/v1.2.3", prerelease = "false", release: rel = "success", npm = "success" } = {}) =>
  evaluate(cratesGuard, {
    cancelled: () => false,
    format: (template, ...args) => template.replace(/\{(\d+)\}/g, (_, i) => args[Number(i)]),
    github: { repository: repo, ref },
    needs: { release: { result: rel }, npm: { result: npm }, resolve: { outputs: { tag: "v1.2.3", prerelease } } },
  });
assert.equal(cratesRuns(), true, "crates.io publication must run for a stable release of this repository");
assert.equal(cratesRuns({ repo: "someone/Codewhale" }), false, "a fork must never reach the crates.io job");
assert.equal(cratesRuns({ ref: "refs/heads/main" }), false, "a dispatch from a branch must never reach the crates.io job");
assert.equal(cratesRuns({ ref: "refs/tags/v9.9.9" }), false, "the ref must be the resolved release tag");
assert.equal(cratesRuns({ prerelease: "true" }), false, "prereleases publish no crates");
assert.equal(cratesRuns({ npm: "failure" }), false, "crates.io publication follows npm");
assert.equal(cratesRuns({ release: "failure" }), false, "crates.io publication follows the GitHub Release");
assert.equal(
  (release.match(/secrets\.CARGO_REGISTRY_TOKEN/g) || []).length,
  1,
  "the crates.io token must be referenced exactly once",
);
const cratesPublish = namedStep(release, "Publish crates to crates.io");
assert.match(cratesPublish, /^        env:\n          CARGO_REGISTRY_TOKEN: \$\{\{ secrets\.CARGO_REGISTRY_TOKEN \}\}$/m, "the token reaches only the publish step's environment");
assert.doesNotMatch(cratesPublish.split("run: |")[1], /\$\{\{/, "the publish script must not interpolate expressions into its command line");
assert.match(cratesPublish, /if \[\[ -z "\$\{CARGO_REGISTRY_TOKEN:-\}" \]\]; then\n\s+echo "::error::Secret CARGO_REGISTRY_TOKEN is not set in the 'release' environment/);
assert.match(cratesPublish, /CARGO_HOME="\$\{root\}\/cargo-home" CARGO_TARGET_DIR="\$\{root\}\/target" \\\n\s+\.\/scripts\/release\/publish-crates\.sh publish/);
const cratesOrder = [
  "Require the clean release tag checkout before crates.io publish",
  "Publish crates to crates.io",
  "Verify crates.io and npm serve the release",
].map((name) => release.indexOf(`      - name: ${name}\n`));
assert.ok(cratesOrder.every((at, i) => at > 0 && (i === 0 || at > cratesOrder[i - 1])), "crates job: tag gate, publish, then registry check");
assert.match(namedStep(release, "Require the clean release tag checkout before crates.io publish"), /require-release-tag-checkout\.sh "\$\{VERSION\}"/);
assert.match(namedStep(release, "Verify crates.io and npm serve the release"), /check-published\.sh "\$\{VERSION\}"/);
assert.doesNotMatch(namedStep(release, "Verify crates.io and npm serve the release"), /secrets\./);
assert.match(read("scripts/release/publish-crates.sh"), /env -u CARGO_REGISTRY_TOKEN cargo publish "\$\{package_args\[@\]\}"/, "the pre-upload verification build must not see the token");

assert.match(releaseDockerfile, /^FROM debian:bookworm-slim$/m);
assert.match(releaseDockerfile, /ca-certificates/);
assert.match(releaseDockerfile, /libdbus-1-3/);
assert.match(releaseDockerfile, /COPY .*bin\/codewhale \/usr\/local\/bin\/codewhale/);
assert.match(releaseDockerfile, /COPY .*bin\/codew \/usr\/local\/bin\/codew/);
assert.match(releaseDockerfile, /^USER codewhale$/m);
assert.doesNotMatch(
  releaseDockerfile,
  /\bcargo\s+build\b|^FROM\s+rust:/m,
  "release container assembly must reuse the already-verified release binaries",
);

assert.match(runbook, /release[- ]candidate/i);
assert.match(runbook, /expected_sha/);
assert.match(runbook, /38/);
assert.match(runbook, /does not create a tag/i);
assert.match(runbook, /explicit.*approval/i);
assert.match(runbook, /last[- ]useful[- ]log/i, "runbook must document the last-useful-log rule (#5496)");
assert.match(runbook, /404 logs/i, "runbook must document the 404-log cancellation rule (#5496)");

const cnbRustGates = cnb.match(
  /\.rust_workspace_gates_stage: &rust_workspace_gates_stage([\s\S]*?)\n\.linux_rust_gates:/,
);
assert.ok(cnbRustGates, "CNB must retain the shared Rust workspace gate");
assert.match(
  cnbRustGates[1],
  /timeout: 45m[\s\S]*export CARGO_BUILD_JOBS=1[\s\S]*export CARGO_PROFILE_TEST_DEBUG=0[\s\S]*cargo check --workspace --all-targets --locked[\s\S]*cargo clippy --workspace --all-targets --all-features --locked -- -D warnings[\s\S]*RUST_MIN_STACK=16777216 sh scripts\/with-hermetic-test-home.sh cargo test --workspace --all-features --locked/,
  "CNB must serialize the memory-heavy Rust gate and preserve the workspace test stack contract",
);
assert.doesNotMatch(
  cnbRustGates[1],
  /export (?:HOME|USERPROFILE|CODEWHALE_HOME)=/,
  "CNB must reuse the shared test-home boundary without overriding legacy migration fixtures",
);

// Cover every test invocation, including named parity and narrow crate gates.
// These launchers protect production dependencies as well as cfg(test) code.
// `release parity` is 4 rather than 3: parity runs the workspace under nextest
// for the same one-process-per-test isolation CI's lanes use, and keeps a
// separate doctest invocation because nextest does not run doctests. release.yml
// itself runs none: its parity job calls release-parity.yml.
let hermeticInvocations = 0;
for (const [label, workflow, expected] of [
  ["CI", ci, 4],
  ["CI test suite", ciSuite, 5],
  ["release", release, 0],
  ["release parity", parityWorkflow, 4],
  ["CNB", cnb, 3],
]) {
  const commands = workflow.split("\n").filter((line) =>
    !line.trimStart().startsWith("#") &&
    // Exclude only this standalone quoted receipt argument. A printf line
    // with command substitution or any appended execution still counts.
    line.trim() !== "'command=sh scripts/with-hermetic-test-home.sh cargo test --workspace --all-features --locked -- --format=pretty'" &&
    /\bcargo (?:test|nextest run)\b/.test(line),
  );
  assert.equal(commands.length, expected, `${label} must retain every Rust test invocation`);
  for (const command of commands) {
    assert.match(command, /sh scripts\/with-hermetic-test-home.sh cargo (?:test|nextest run)\b/,
      `${label} Rust tests must use the shared test-home boundary`);
  }
  hermeticInvocations += commands.length;
}
console.log(`Hermetic Rust workflow invocations OK: ${hermeticInvocations} checks passed.`);

const nextest = read(".config/nextest.toml");
const integrationGroup = nextest.search(/^filter = 'package\(codewhale-tui\) & binary\(integration\)'$/m);
const telemetryGroup = nextest.indexOf(
  "filter = 'package(codewhale-tui) & binary(integration) & test(/^telemetry_contract::/)'",
);
const execGroup = nextest.indexOf(
  "filter = 'package(codewhale-tui) & binary(integration) & test(/^exec_persistent_service::/)'",
);
assert.ok(integrationGroup >= 0, "nextest must bound the integration binary");
assert.ok(
  telemetryGroup >= 0 && telemetryGroup < integrationGroup,
  "telemetry-contract override must precede binary(integration); first matching group wins",
);
assert.ok(
  execGroup >= 0 && execGroup < integrationGroup,
  "exec_persistent_service override must precede binary(integration); first matching group wins",
);
assert.match(nextest, /exec-persistent-service = \{ max-threads = 1 \}/);
assert.equal(
  (cnb.match(/^\s+- \*rust_workspace_gates_stage$/gm) || []).length,
  2,
  "both CNB Rust pipelines must reuse the constrained workspace gate",
);

const cnbPreflight = cnb.match(
  /\.linux_release_preflight: &linux_release_preflight([\s\S]*?)\nmain:/,
);
assert.ok(cnbPreflight, "CNB must retain a dedicated release preflight");
const cnbBuild = cnbPreflight[1].indexOf(
  "cargo build --jobs 2 --release --locked -p codewhale-cli",
);
const cnbAlias = cnbPreflight[1].indexOf(
  "cp target/release/codewhale target/release/codew",
);
const cnbSmoke = cnbPreflight[1].indexOf("node scripts/release/npm-wrapper-smoke.js");
assert.ok(cnbBuild >= 0, "CNB release preflight must build the consolidated runtime");
assert.ok(cnbAlias > cnbBuild, "CNB release preflight must materialize codew after the build");
assert.ok(cnbSmoke > cnbAlias, "CNB release preflight must materialize codew before smoke");

const cnbTagRelease = cnb.match(/\$:\n  tag_push:\n([\s\S]*)$/);
assert.ok(cnbTagRelease, "CNB must retain a tag release pipeline");
const cnbTagStamp = cnbTagRelease[1].indexOf(
  'export CODEWHALE_BUILD_SHA="$commit_sha"',
);
const cnbTagBuild = cnbTagRelease[1].indexOf(
  "cargo build --jobs 2 --release --locked \\",
);
const cnbTagVersionCheck = cnbTagRelease[1].indexOf(
  "./scripts/release/check-versions.sh --require-dated-release",
);
assert.ok(cnbTagVersionCheck >= 0, "CNB publication must reject undated source candidates");
for (const [label, workflow] of [["release-candidate.yml", candidate], ["release.yml", release]]) {
  assert.match(
    workflow,
    /\.\/scripts\/release\/check-versions\.sh --require-dated-release/,
    `${label} must reject undated source candidates before building`,
  );
}
assert.ok(cnbTagVersionCheck < cnbTagBuild, "CNB must validate release notes before building public assets");
assert.match(cnbTagRelease[1], /checkout_sha="\$\(git rev-parse 'HEAD\^\{commit\}'\)"/);
assert.match(cnbTagRelease[1], /commit_sha="\$\{CNB_COMMIT:-\$\{checkout_sha\}\}"/);
assert.match(cnbTagRelease[1], /CNB_COMMIT[\s\S]*does not match checkout[\s\S]*exit 1/);
assert.ok(cnbTagStamp >= 0, "CNB tag releases must stamp the consolidated runtime");
assert.ok(cnbTagBuild > cnbTagStamp, "CNB tag releases must stamp before compiling");

assert.doesNotMatch(
  archiveInstaller,
  /cargo install codewhale --locked/,
  "glibc recovery must name the published codewhale-cli crate",
);
assert.equal(
  (archiveInstaller.match(/cargo install codewhale-cli --locked/g) || []).length,
  2,
  "both glibc recovery branches must name codewhale-cli",
);
assert.doesNotMatch(
  archiveInstaller,
  /install_binary "\$SCRIPT_DIR\/[^"]+" "\$BIN_DIR\/codewhale-tui"/,
  "archive installs must not write the retired codewhale-tui command",
);
assert.doesNotMatch(
  cliDispatcher,
  /codewhale_config::auto_model::classify/,
  "the CLI dispatcher must leave auto routing to the provider-aware runtime",
);

// #5496: every release-lane job carries an explicit `timeout-minutes`.
//
// GitHub's default is 360 minutes, so an assigned-but-dead runner sits for six
// hours before anything reclaims it — observed on the v0.9.9 train as a job
// stuck `in_progress` with 404 logs. Timeouts are containment, not recovery:
// the runbook keeps the 404-log cancel/rerun rule for infrastructure failures.
//
// A job that calls a reusable workflow (`uses:`) cannot carry the key at all —
// GitHub rejects it — so the callee owns its own caps. That is why the artifact
// bounds live in release-artifacts.yml rather than in its callers.
function timeoutMinutes(value) {
  const literal = /^\d+$/.test(value);
  const conditional = value.match(
    /^\$\{\{\s*startsWith\(matrix\.os,\s*'macos-'\)\s*&&\s*(\d+)\s*\|\|\s*(\d+)\s*\}\}$/,
  );
  if (!literal && !conditional) return null;
  const macos = Number(literal ? value : conditional[1]);
  const other = Number(literal ? value : conditional[2]);
  if (![macos, other].every((cap) => Number.isInteger(cap) && cap > 0 && cap <= 360)) {
    return null;
  }
  return { macos, other };
}

function jobsWithoutTimeout(source) {
  const lines = source.split("\n");
  const jobsAt = lines.findIndex((line) => /^jobs:\s*$/.test(line));
  assert.notEqual(jobsAt, -1, "workflow must declare jobs");
  const offenders = [];
  for (let i = jobsAt + 1; i < lines.length; i += 1) {
    const header = lines[i].match(/^  ([A-Za-z0-9_-]+):\s*$/);
    if (!header) continue;
    let reusable = false;
    let capped = false;
    for (let j = i + 1; j < lines.length; j += 1) {
      if (/^  [A-Za-z0-9_-]+:\s*$/.test(lines[j])) break;
      if (/^    uses:/.test(lines[j])) reusable = true;
      const timeout = lines[j].match(/^    timeout-minutes:\s*(.+?)\s*$/);
      if (timeout && timeoutMinutes(timeout[1])) capped = true;
    }
    if (!reusable && !capped) offenders.push(header[1]);
  }
  return offenders;
}

assert.deepEqual(
  jobsWithoutTimeout("jobs:\n  uncapped:\n    runs-on: ubuntu-latest\n"),
  ["uncapped"],
  "jobsWithoutTimeout must detect an uncapped job",
);
assert.deepEqual(
  jobsWithoutTimeout("jobs:\n  reusable:\n    uses: ./.github/workflows/reusable.yml\n"),
  [],
  "jobsWithoutTimeout must skip reusable workflow callers",
);
assert.deepEqual(
  jobsWithoutTimeout("jobs:\n  capped:\n    runs-on: ubuntu-latest\n    timeout-minutes: 15\n"),
  [],
  "jobsWithoutTimeout must accept a capped job",
);

for (const [name, source] of [
  ["release-candidate.yml", candidate],
  ["release-artifacts.yml", artifacts],
  ["release.yml", release],
  ["release-parity.yml", parityWorkflow],
  ["release-republish.yml", republish],
  ["ci.yml", ci],
  ["ci-test-suite.yml", ciSuite],
  ["nightly.yml", nightly],
]) {
  assert.deepEqual(
    jobsWithoutTimeout(source),
    [],
    `${name}: every job must set timeout-minutes (#5496)`,
  );
}

function jobTimeout(source, job, platform = "other") {
  const match = source.match(
    new RegExp(`^  ${job}:\\n(?:.*\\n)*?    timeout-minutes: (.+)$`, "m"),
  );
  assert.ok(match, `${job} must declare timeout-minutes`);
  const caps = timeoutMinutes(match[1].trim());
  assert.ok(caps, `${job} must declare a bounded timeout`);
  return caps[platform];
}

const macosTimeout = "${{ startsWith(matrix.os, 'macos-') && 360 || 210 }}";
assert.deepEqual(timeoutMinutes(macosTimeout), { macos: 360, other: 210 });
for (const invalid of [
  "0", "361", "Infinity", "${{ matrix.timeout }}",
  "${{ startsWith(matrix.os, 'macos-') && 361 || 210 }}",
  "${{ startsWith(matrix.os, 'macos-') && 360 || 0 }}",
]) {
  assert.equal(timeoutMinutes(invalid), null, `${invalid} must not count as a bounded cap`);
}
assert.deepEqual(
  jobsWithoutTimeout(`jobs:\n  capped:\n    timeout-minutes: ${macosTimeout}\n`),
  [],
);
assert.equal(jobTimeout(artifacts, "build", "macos"), 360);
assert.equal(jobTimeout(artifacts, "build"), 210);
const artifactCacheSetup = artifacts.match(
  /      - uses: mozilla-actions\/sccache-action@[^\n]+\n(?:(?!      - ).*\n)*/,
);
assert.ok(artifactCacheSetup, "artifact compiler cache setup must be explicit");
assert.match(artifactCacheSetup[0], /^        if: runner\.os == 'Linux'$/m);
assert.match(
  namedStep(artifacts, "Enable sccache"),
  /^        if: steps\.sccache\.outcome == 'success' && runner\.os == 'Linux'$/m,
);

assert.equal(jobTimeout(candidate, "resolve"), 10);
assert.equal(jobTimeout(candidate, "web"), 15);
assert.equal(jobTimeout(artifacts, "pin"), 10);
assert.ok(
  jobTimeout(artifacts, "build") >= jobTimeout(ci, "test"),
  "native artifacts must allow the full CI cold-build budget",
);
for (const job of ["bundle", "windows-installer", "assemble", "smoke"]) {
  assert.equal(jobTimeout(artifacts, job), 15, `${job} must keep the 15m packaging cap`);
}
assert.equal(
  jobTimeout(nightly, "build"), jobTimeout(artifacts, "build"),
  "nightly and non-macOS release builds must share the cold-build allowance",
);
assert.equal(jobTimeout(release, "resolve"), 10);
// The 0.10.1 cold parity build exhausted 45 minutes before tests started.
// Reuse the full CI suite's budget rather than pinning an older release's cap.
assert.ok(
  jobTimeout(parityWorkflow, "parity") >= jobTimeout(ci, "test"),
  "release parity must allow the full CI suite's cold-build budget",
);

const pinnedToolchain = read("rust-toolchain.toml").match(/^channel\s*=\s*"([^"]+)"/m)[1];
assert.match(pinnedToolchain, /^\d+\.\d+\.\d+$/, "rust-toolchain.toml must pin an exact Rust release");
const msrv = read("Cargo.toml").match(/^rust-version\s*=\s*"([^"]+)"/m)[1];
assert.match(msrv, /^\d+\.\d+$/, "Cargo.toml must declare a minor MSRV");
const escapeRegExp = (value) => value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
const stripWorkflowComments = (source) =>
  source
    .split("\n")
    .map((line) => line.replace(/(^|\s)#.*$/, ""))
    .join("\n");
const workflowDir = path.join(repoRoot, ".github", "workflows");
const workflowSources = new Map();
for (const file of fs.readdirSync(workflowDir).filter((name) => /\.ya?ml$/.test(name)).sort()) {
  workflowSources.set(file, stripWorkflowComments(read(`.github/workflows/${file}`)));
}
const ciSource = workflowSources.get("ci.yml");
const msrvHeader = /^  msrv:[ \t]*$/m.exec(ciSource);
assert.ok(msrvHeader, "ci.yml must keep an MSRV job");
const msrvStart = msrvHeader.index;
const afterMsrvHeader = msrvStart + msrvHeader[0].length;
const nextJob = /^  \S/m.exec(ciSource.slice(afterMsrvHeader));
const msrvEnd = nextJob ? afterMsrvHeader + nextJob.index : ciSource.length;
const selectorValue = (value) => value.trim().replace(/^(["'])(.*)\1$/, "$2");
const inMsrvJob = (index) => index >= msrvStart && index < msrvEnd;
for (const [file, source] of workflowSources) {
  const selectors = [
    ...[...source.matchAll(/dtolnay\/rust-toolchain@([^\s]+)/g)].map((m) => ["action ref", m[1], m.index]),
    ...[...source.matchAll(/^[ \t]+toolchain:[ \t]*([^\r\n]*)$/gm)].map((m) => ["toolchain input", selectorValue(m[1]), m.index]),
    ...[...source.matchAll(/^[ \t]+rust-version:[ \t]*([^\r\n]*)$/gm)].map((m) => ["rust-version input", selectorValue(m[1]), m.index]),
    ...[...source.matchAll(/^[ \t]+RUSTUP_TOOLCHAIN:[ \t]*([^\r\n]*)$/gm)].map((m) => ["RUSTUP_TOOLCHAIN", selectorValue(m[1]), m.index]),
    ...[...source.matchAll(/\bcargo\s+\+\s*["']?([^\s"']+)/g)].map((m) => ["cargo + selector", m[1], m.index]),
  ];
  for (const [kind, value, index] of selectors) {
    if (kind === "action ref" && (/^[0-9a-f]{40}$/.test(value) || value === "master")) continue;
    const expected = file === "ci.yml" && inMsrvJob(index) ? msrv : file === "toolchain-drift.yml" ? "stable" : pinnedToolchain;
    assert.equal(value, expected, `${file}: ${kind} ${value} must equal ${expected}`);
  }
  assert.doesNotMatch(source, /rustup (?:target|component) add --toolchain/, `${file}: rustup adds must follow rust-toolchain.toml`);
}
const msrvJob = ciSource.slice(msrvStart, msrvEnd);
assert.match(msrvJob, new RegExp(`RUSTUP_TOOLCHAIN: "${escapeRegExp(msrv)}"`), "the MSRV job must override rust-toolchain.toml for every step");
assert.match(msrvJob, new RegExp(`toolchain: "?${escapeRegExp(msrv)}"?`));
assert.match(msrvJob, new RegExp(`cargo \\+${escapeRegExp(msrv)} check --workspace --locked`));
assert.doesNotMatch(msrvJob, new RegExp(`\\b${escapeRegExp(pinnedToolchain)}\\b`), "the MSRV job must not select the pinned release toolchain");

const rootDockerfile = read("Dockerfile");
const devcontainerDockerfile = read(".devcontainer/Dockerfile");
const devcontainerConfig = read(".devcontainer/devcontainer.json");
const tencentCnb = read("deploy/tencent-lighthouse/cnb/cnb.yml.example");
const pinnedTag = `${pinnedToolchain}-bookworm`;
for (const [label, source] of [
  ["Dockerfile", rootDockerfile],
  [".devcontainer/Dockerfile", devcontainerDockerfile],
]) {
  assert.match(source, new RegExp(`^ARG RUST_VERSION=${escapeRegExp(pinnedToolchain)}$`, "m"), `${label} must default RUST_VERSION to the pinned toolchain`);
  assert.match(source, /^FROM .*\brust:\$\{RUST_VERSION\}/m, `${label} must build from the RUST_VERSION image`);
}
assert.match(devcontainerConfig, new RegExp(`"RUST_VERSION":\\s*"${escapeRegExp(pinnedToolchain)}"`), ".devcontainer/devcontainer.json must pass the pinned RUST_VERSION build arg");
for (const [label, source] of [
  [".cnb.yml", cnb],
  ["deploy/tencent-lighthouse/cnb/cnb.yml.example", tencentCnb],
]) {
  const tags = [...stripWorkflowComments(source).matchAll(/^[ \t]*image:[ \t]*([^\r\n]*)$/gm)]
    .map((m) => selectorValue(m[1]))
    .filter((value) => value.startsWith("rust:"))
    .map((value) => value.slice("rust:".length));
  assert.ok(tags.length > 0, `${label} must declare a Rust build image`);
  assert.deepEqual([...new Set(tags)], [pinnedTag], `${label}: Rust build images must match rust-toolchain.toml`);
}

const releaseMacosStep = namedStep(artifacts, "Choose the macOS build runner").match(/        run: \|\n([\s\S]*)/)[1].replace(/^ {10}/gm, "");
for (const [event, ref, repo, requested, variable, expected] of [
  ["pull_request", "refs/pull/1/merge", "codewhale-hq/Codewhale", "self-hosted", "true", "false"],
  ["pull_request_target", "refs/heads/main", "codewhale-hq/Codewhale", "self-hosted", "true", "false"],
  ["push", "refs/heads/main", "codewhale-hq/Codewhale", "self-hosted", "true", "false"],
  ["push", "refs/tags/nightly", "codewhale-hq/Codewhale", "self-hosted", "true", "false"],
  ["schedule", "refs/heads/main", "codewhale-hq/Codewhale", "default", "true", "false"],
  ["workflow_dispatch", "refs/heads/ci/x", "someone/Codewhale", "self-hosted", "true", "false"],
  ["push", "refs/tags/v0.10.4", "someone/Codewhale", "default", "true", "false"],
  ["push", "refs/tags/v0.10.4", "codewhale-hq/Codewhale", "default", "false", "false"],
  ["push", "refs/tags/v0.10.4", "codewhale-hq/Codewhale", "default", "true", "true"],
  ["push", "refs/tags/v0.10.4", "codewhale-hq/Codewhale", "hosted", "true", "false"],
  ["workflow_dispatch", "refs/heads/ci/x", "codewhale-hq/Codewhale", "", "", "false"],
  ["workflow_dispatch", "refs/heads/ci/x", "codewhale-hq/Codewhale", "self-hosted", "false", "true"],
]) {
  const out = path.join(fs.mkdtempSync(path.join(require("node:os").tmpdir(), "cw-release-macos-")), "out");
  execFileSync("bash", ["-c", releaseMacosStep], {
    env: { PATH: process.env.PATH, GITHUB_OUTPUT: out, EVENT_NAME: event, EVENT_REF: ref, THIS_REPO: repo, REQUESTED: requested, SWITCH: variable },
  });
  assert.equal(fs.readFileSync(out, "utf8"), `self_hosted=${expected}\n`, `release macOS runner: ${event} ${ref} ${repo} ${requested}/${variable}`);
}
const releaseBuildRunsOn = jobBlock(artifacts, "build").match(/^    runs-on: (.+)$/m)[1];
assert.equal(
  releaseBuildRunsOn,
  `\${{ startsWith(matrix.os, 'macos-') && needs.pin.outputs.macos_self_hosted == 'true' && fromJSON('["self-hosted","macOS","ARM64","codewhale-mac"]') || (matrix.os == 'ubuntu-latest' && 'ubuntu-24.04' || matrix.os) }}`,
  "only macOS release builds may use the self-hosted Mac, and only when pin chose it",
);
const releaseBuild = jobBlock(artifacts, "build");
const freshReleaseHome = namedStep(releaseBuild, "Fresh rustup, Cargo home and temp for a self-hosted release build");
assert.match(freshReleaseHome, /rm -rf "\$\{fresh\}"/);
for (const remap of [/"\$\{CARGO_HOME\}=\/cargo"/, /"\$\(cd "\$\{fresh\}" && pwd -P\)\/\.cargo=\/cargo"/, /"\$\{GITHUB_WORKSPACE\}=\/codewhale"/, /"\$\(cd "\$\{GITHUB_WORKSPACE\}" && pwd -P\)=\/codewhale"/]) {
  assert.match(freshReleaseHome, remap, "self-hosted shipping binaries must not embed the build machine's home or workspace paths");
}
assert.match(freshReleaseHome, /CARGO_ENCODED_RUSTFLAGS=/);
assert.match(namedStep(releaseBuild, "Start the self-hosted release build from an empty target"), /rm -rf target\n\s+test -z "\$\(git status --porcelain --ignored\)"/);
assert.match(releaseBuild, /uses: Swatinem\/rust-cache@[^\n]+\n        if: runner\.environment != 'self-hosted'\n/, "self-hosted shipping builds must not restore or save a shared cache");
assert.match(candidate, /^      macos_runner: \$\{\{ inputs\.macos_runner \}\}$/m);

let pinnedRunsOn = 0;
for (const [file, source] of workflowSources) {
  for (const [, value] of source.matchAll(/^[ \t]*runs-on:[ \t]*(.+)$/gm)) {
    pinnedRunsOn += 1;
    assert.doesNotMatch(
      value.replace(/==\s*'ubuntu-latest'/g, ""),
      /ubuntu-latest/,
      `${file}: runs-on must name ubuntu-24.04, never ubuntu-latest: ${value}`,
    );
    for (const [, key] of value.matchAll(/matrix\.(\w+)/g)) {
      const listsUbuntuLatest = new RegExp(`^[ \\t-]*${key}:.*ubuntu-latest`, "m").test(source);
      if (listsUbuntuLatest) {
        assert.match(
          value,
          new RegExp(`matrix\\.${key} == 'ubuntu-latest' && 'ubuntu-24\\.04'`),
          `${file}: runs-on must map matrix.${key} ubuntu-latest to ubuntu-24.04: ${value}`,
        );
      }
    }
  }
}
assert.ok(pinnedRunsOn > 50, "runs-on pin contract must scan every workflow");

const packagePreflight = read(".github/workflows/package-preflight.yml");
assert.match(packagePreflight, /^on:\n  workflow_dispatch:\n    inputs:\n      expected_sha:\n/m);
assert.match(packagePreflight, /^permissions:\n  contents: read\n\n/m);
assert.doesNotMatch(packagePreflight, /secrets\.|: write\b|^    environment:|\bpublish-crates\.sh publish|\brelease-artifacts\.yml|\brelease-candidate\.yml/m);
for (const job of ["crates", "windows"]) {
  const block = jobBlock(packagePreflight, job);
  assert.match(block, /EXPECTED_SHA: \$\{\{ inputs\.expected_sha \}\}/);
  assert.match(block, /test "\$GITHUB_REF" = refs\/heads\/main/);
  assert.match(block, /test "\$EXPECTED_SHA" = "\$GITHUB_SHA"/);
  assert.match(block, /test "\$\(git rev-parse HEAD\)" = "\$GITHUB_SHA"/);
  assert.match(block, /persist-credentials: false/);
}
const verifyCrates = namedStep(packagePreflight, "Verify extracted crates without uploading");
assert.match(verifyCrates, /set -euo pipefail/);
assert.match(verifyCrates, /CARGO_HOME="\$root\/cargo-home" CARGO_TARGET_DIR="\$root\/target"/);
assert.match(verifyCrates, /\.\/scripts\/release\/publish-crates\.sh dry-run /);
const verifyWindows = jobBlock(packagePreflight, "windows");
assert.deepEqual(valuesForKey(verifyWindows, "target"), ["x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc"]);
assert.match(verifyWindows, /test "\$EXPECTED_ARCH" = "\$RUNNER_ARCH"/);
assert.match(verifyWindows, /build --profile dist --locked --target "\$TARGET" -p codewhale-cli/);
assert.match(verifyWindows, /cp "\$bin_dir\/codewhale\.exe" "\$bin_dir\/codew\.exe"\s+cmp "\$bin_dir\/codewhale\.exe" "\$bin_dir\/codew\.exe"\s+for binary in codewhale codew/);
assert.match(verifyWindows, /check-windows-imports\.py --expected-machine \$env:PLATFORM/);
assert.match(verifyWindows, /windows-terminal-clipboard\.mjs/);
assert.deepEqual([...packagePreflight.matchAll(/^ +path: (.+)$/gm)].map((match) => match[1]), [
  "${{ runner.temp }}/package-preflight/verification.log",
  "${{ runner.temp }}/windows-imports-${{ matrix.platform }}/",
  "${{ runner.temp }}/windows-clipboard/",
]);

const candidateConcurrency = candidate.match(/^concurrency:\n  group: (.+)\n  cancel-in-progress: (.+)$/m);
const candidateRun = (ref, sha) => {
  const context = { github: { ref, sha }, startsWith: (value, prefix) => value.startsWith(prefix) };
  const value = (raw) => raw.replace(/\$\{\{ (.+?) \}\}/g, (_, expression) => vm.runInNewContext(expression, context));
  return [value(candidateConcurrency[1]), value(candidateConcurrency[2])];
};
assert.equal(candidateRun("refs/heads/ci/x", "a")[0], candidateRun("refs/heads/ci/x", "b")[0], "a newer candidate on a ci/ branch replaces the older one");
assert.equal(candidateRun("refs/heads/ci/x", "a")[1], "true");
for (const ref of ["refs/heads/main", "refs/tags/v1.2.3", "refs/heads/release/1"]) {
  assert.notEqual(candidateRun(ref, "a")[0], candidateRun(ref, "b")[0], `${ref} candidates are keyed by SHA`);
  assert.equal(candidateRun(ref, "a")[1], "false", `${ref} candidates are never cancelled`);
}
const nightlyCandidate = read(".github/workflows/nightly-candidate.yml");
const fullCiReceipt = read("scripts/release/require-full-ci-receipt.sh");
assert.match(nightlyCandidate, /^  schedule:\n    - cron: '\d+ \d+ \* \* \*'\n  workflow_dispatch:\n/m);
assert.match(nightlyCandidate, /^concurrency:\n  group: nightly-candidate\n  cancel-in-progress: false\n/m);
assert.deepEqual(jobsWithoutTimeout(nightlyCandidate), [], "nightly-candidate.yml: every job must set timeout-minutes");
assert.doesNotMatch(nightlyCandidate, /secrets\./, "the nightly dispatcher must hold no secret");
for (const forbidden of [/contents:\s*write/, /packages:\s*write/, /\bgh release\b/, /\bnpm publish\b/, /\bcargo publish\b/, /\bgit push\b/, /\bgit tag\b/, /release\.yml/]) {
  assert.doesNotMatch(nightlyCandidate, forbidden, "the nightly dispatcher must not publish or start a release");
}
const nightlyDecide = namedStep(nightlyCandidate, "Decide whether main needs a candidate");
assert.match(nightlyDecide, /commits\/main/, "the nightly builds main's tip");
assert.match(nightlyDecide, /release-candidate\.yml\/runs\?head_sha=\$\{sha\}/, "skip a SHA that already has a candidate");
assert.match(nightlyDecide, /select\(\.status != "completed"\)/, "never stack a candidate on one still building");
assert.match(nightlyDecide, /require-full-ci-receipt\.sh "\$\{GITHUB_REPOSITORY\}" "\$\{sha\}"/, "build only a main with green full CI");
const nightlyDispatch = namedStep(nightlyCandidate, "Dispatch release-candidate.yml for main");
assert.match(nightlyDispatch, /if: steps\.decide\.outputs\.decision == 'dispatch' && !inputs\.dry_run/);
assert.match(
  nightlyDispatch,
  /gh workflow run release-candidate\.yml --repo "\$\{GITHUB_REPOSITORY\}" --ref main \\\n\s+-f expected_sha="\$\{SHA\}" -f nightly=true/,
  "the nightly must dispatch (not call) the candidate so release.yml finds a workflow_dispatch receipt",
);
assert.match(
  candidate,
  /CODEWHALE_RELEASE_SIGNING_KEY: \$\{\{ !inputs\.nightly && secrets\.CODEWHALE_RELEASE_SIGNING_KEY \|\| '' \}\}/,
  "a nightly candidate must never receive the release signing key",
);
assert.match(
  release,
  /retention_days: 14\n\s+require_signature: true\n\s+secrets:\n\s+CODEWHALE_RELEASE_SIGNING_KEY: \$\{\{ secrets\.CODEWHALE_RELEASE_SIGNING_KEY \}\}/,
  "the tag release must require a signed checksum manifest",
);
assert.match(
  namedStep(artifacts, "Sign the checksum manifest when the release key is configured"),
  /if \[\[ -z "\$\{CODEWHALE_RELEASE_SIGNING_KEY\}" \]\]; then\n\s+if \[\[ "\$\{REQUIRE_SIGNATURE\}" == "true" \]\]; then\n[^\n]+\n\s+exit 1\n/,
  "a release that requires a signature must fail when the key is absent",
);
assert.match(
  namedStep(candidate, "Check version and OHOS release contracts"),
  /if \[\[ "\$\{NIGHTLY\}" == "true" \]\]; then\n\s+\.\/scripts\/release\/check-versions\.sh\n\s+else\n\s+\.\/scripts\/release\/check-versions\.sh --require-dated-release\n/,
  "only the nightly may build an undated main; every other candidate keeps the dated-release gate",
);
for (const job of ["Change detection", "Lint", "Shared-process tests"]) {
  assert.ok(jobNames(ci, { crate: "", filter: "" }).includes(job) || ci.split("\n").includes(`    name: ${job}`), `ci.yml must still name the "${job}" job`);
  assert.ok(fullCiReceipt.includes(`"${job}"`), `require-full-ci-receipt.sh must check "${job}"`);
}
const requiredWindowsGate = jobBlock(ci, "test-windows-required");
assert.match(requiredWindowsGate, /^    needs: \[changes, test-windows\]\n/m, "the required Windows gate must wait for change detection and the Windows test workflow");
assert.match(jobIf(ci, "test-windows-required"), /always\(\)/, "the required Windows gate must run after a failed Windows test workflow");
assert.match(
  namedStep(requiredWindowsGate, "Require the Windows test workflow to pass"),
  /WINDOWS_TEST_RESULT.*\n[\s\S]*if \[\[ "\$\{WINDOWS_TEST_RESULT\}" != "success" \]\]; then[\s\S]*exit 1/,
  "the required Windows gate must fail unless the Windows workflow succeeded",
);
assert.match(ci, /^    name: Scoped test \(/m, "ci.yml must still name the Scoped test job");
assert.match(ciSuite, /^    name: Suite check\n/m, "ci-test-suite.yml must still name the Suite check job");
for (const os of ["ubuntu-latest", "macos-latest", "windows-latest"]) {
  assert.match(ci, new RegExp(`^    name: Sharded tests \\(${os}\\)\\n`, "m"), `ci.yml must still run Sharded tests (${os})`);
  assert.ok(
    fullCiReceipt.includes(`"Sharded tests (${os}) / Suite check"`),
    `require-full-ci-receipt.sh must require the ${os} Suite check`,
  );
}
assert.ok(
  ci.includes("bash scripts/release/require-full-ci-receipt.test.sh\n"),
  "ci.yml must run the full-CI receipt tests",
);

const mainLanding = read(".github/workflows/main-landing.yml");
const landingPreflight = jobBlock(mainLanding, "preflight");
assert.match(mainLanding, /^  push:\n    branches: \[main\]\n/m, "the landing gate must run on every push to main");
assert.doesNotMatch(landingPreflight, /scripts\/preflight\.sh/, "the landing preflight must invoke direct checks instead of retired scripts/preflight.sh");
const fastGates = JSON.parse(execFileSync("python3", ["-B", path.join(repoRoot, "scripts/ci/fast-gates.py"), "--list"], { encoding: "utf8" }))
  .flatMap((gate) => gate.commands.map((command) => command.join(" ")));
for (const cmd of [
  "cargo fmt --all -- --check",
  "bash scripts/sync-changelog.sh --check",
  "python3 scripts/release/compile-changelog.py --check",
  "python3 scripts/check-readme-translations.py",
  "python3 scripts/check-dead-code-budget.py",
  "python3 scripts/check-blocking-calls-budget.py",
  "python3 scripts/check-swallowed-errors-budget.py",
  "python3 scripts/check-file-size-budget.py",
  "python3 scripts/check-bare-git.py",
  "python3 scripts/check-tui-locale-parity.py",
]) {
  assert.ok(fastGates.includes(cmd), `the fast gates must run ${cmd}`);
}
for (const cmd of [
  "python3 scripts/ci/fast-gates.py",
  "node web/scripts/check-facts.mjs",
  "node web/scripts/check-cloud-facts.mjs",
  "node web/scripts/check-release-docs.mjs",
  "node web/scripts/check-runtime-routes.mjs",
  'python3 scripts/check-behaviour-line.py --guards-only "${base}" HEAD',
  'bash scripts/release/check-feature-release-notes.sh "${base}" HEAD',
]) {
  assert.ok(landingPreflight.includes(cmd), `the landing preflight must run ${cmd}`);
}
assert.doesNotMatch(landingPreflight, /^    if:/m, "the landing preflight must never be skipped");
const landingDispatch = namedStep(mainLanding, "Run ci.yml with every gate on the pushed commit");
const landingReceipt = landingDispatch.indexOf(
  'if receipt="$(bash scripts/release/require-full-ci-receipt.sh "${GITHUB_REPOSITORY}" "${GITHUB_SHA}" 2>&1)"; then',
);
const landingFullRun = landingDispatch.indexOf(
  'gh workflow run ci.yml --repo "${GITHUB_REPOSITORY}" --ref main -f expected_sha="${GITHUB_SHA}"',
);
assert.ok(landingReceipt >= 0, "the landing gate may skip only on a full-CI receipt for the exact pushed SHA");
assert.ok(landingFullRun > landingReceipt, "without that receipt the landing gate must dispatch the full suite");
assert.equal((landingDispatch.match(/exit 0/g) || []).length, 1, "the only early exit is the receipt branch");
assert.match(landingDispatch, /set -euo pipefail\n/);

assert.deepEqual(jobsWithoutTimeout(mainLanding), [], "main-landing.yml: every job must set timeout-minutes");
assert.doesNotMatch(
  mainLanding,
  /secrets\.|CLOUDFLARE_|npm run deploy|cf deploy/,
  "the landing gate must never hold Cloudflare credentials or deploy",
);
const landingWeb = jobBlock(mainLanding, "web");
assert.match(landingWeb, /^    needs: web_changes$/m);
assert.equal(
  evaluate(jobIf(mainLanding, "web"), { needs: { web_changes: { outputs: { web: "true" } } } }),
  true,
  "landing web gates must run when a website input changed",
);
assert.equal(
  evaluate(jobIf(mainLanding, "web"), { needs: { web_changes: { outputs: { web: "false" } } } }),
  false,
  "landing web gates must skip unrelated commits",
);
assert.match(landingWeb, /^      run:\n        working-directory: web$/m);
assert.match(landingWeb, /fetch-depth: 0/);
assert.match(landingWeb, /cache-dependency-path: web\/package-lock\.json/);
for (const [label, source] of [
  ["main-landing.yml", landingWeb],
  ["web.yml", jobBlock(read(".github/workflows/web.yml"), "lint")],
]) {
  const order = ["npm ci", "npm test", "npm run check"].map((cmd) => source.indexOf(`run: ${cmd}\n`));
  assert.ok(
    order.every((at, i) => at >= 0 && (i === 0 || at > order[i - 1])),
    `${label} must run npm ci, npm test, and npm run check in order`,
  );
}
for (const match of [...jobBlock(mainLanding, "web_changes").matchAll(/uses:\s+([^@\s]+)@([^#\s]+)/g), ...landingWeb.matchAll(/uses:\s+([^@\s]+)@([^#\s]+)/g)]) {
  assert.match(match[2], /^[0-9a-f]{40}$/, `main-landing.yml ${match[1]} must pin a full commit SHA`);
}
const landingWebDetect = namedStep(jobBlock(mainLanding, "web_changes"), "Detect website input changes");
assert.match(landingWebDetect, /EVENT_NAME.*==.*"workflow_dispatch"/);
const landingWebCase = landingWebDetect.match(/\n( +)case "\$\{path\}" in\n[\s\S]*?\n\1esac\n/)?.[0];
assert.ok(landingWebCase, "main-landing.yml must declare the website input path case block");
function classifyLandingWeb(paths) {
  const script = `while IFS= read -r path; do web=false\n${landingWebCase}\nprintf '%s\\t%s\\n' "$web" "$path"; done`;
  const out = execFileSync("bash", ["-c", script], { input: `${paths.join("\n")}\n`, encoding: "utf8" });
  return new Map(out.trim().split("\n").map((line) => line.split("\t").reverse()));
}
const docsMapSources = [...read("web/lib/docs-map.ts").matchAll(/repoSource:\s*(\[[^\]]+\]|"[^"]+")/g)].flatMap(
  (m) => [...m[1].matchAll(/"([^"#]+)(?:#[^"]*)?"/g)].map((hit) => hit[1]),
);
const featureDocSources = [...read("docs/features.toml").matchAll(/^\s*docs\s*=\s*"([^"#]+)(?:#[^"]*)?"/gm)].map(
  (m) => m[1],
);
const publicSurfaceMatrix = JSON.parse(read("docs/public-surface-facts.json"));
const matrixSources = [];
(function collectSources(value) {
  if (Array.isArray(value)) value.forEach(collectSources);
  else if (value && typeof value === "object") {
    for (const [k, v] of Object.entries(value)) {
      if (k === "sources" || k === "creditSources") matrixSources.push(...v);
      else collectSources(v);
    }
  }
})(publicSurfaceMatrix);
const mustTriggerWebGates = [
  ...new Set([
    "web/package.json",
    "web/app/[locale]/page.tsx",
    "web/data/latest-published-release.json",
    "web/scripts/derive-facts.mjs",
    "docs/features.toml",
    "docs/contributors.json",
    "docs/public-surface-facts.json",
    "docs/cloud-facts/stable.json",
    "docs/cloud-facts/fixtures/envelope-stable-v7.json",
    "docs/i18n/README.zh-CN.md",
    "docs/zh_hans/INSTALL.md",
    "docs/zh_hans/GUIDE.md",
    "docs/zh_hans/MODES.md",
    "docs/RUNTIME_ROUTES.md",
    "CHANGELOG.md",
    "Cargo.toml",
    "CONTRIBUTING.md",
    "LICENSE",
    "README.md",
    "npm/codewhale/package.json",
    "npm/codewhale/README.md",
    "npm/codewhale/scripts/artifacts.js",
    "crates/config/assets/provider_descriptors.json",
    "crates/config/assets/models_dev.bundled.json",
    "crates/config/src/cloud_facts/keys.rs",
    "crates/config/src/app_mode.rs",
    "crates/sandbox/src/lib.rs",
    "crates/engine/src/tools/registry.rs",
    "crates/engine/src/core/engine/tool_catalog.rs",
    "crates/app-server/src/runtime_api.rs",
    "crates/app-server/src/runtime_web/target.mjs",
    "crates/palette/src/rgb.rs",
    "crates/cli/Cargo.toml",
    "crates/execpolicy/src/approval_mode.rs",
    "crates/runtime/src/config.rs",
    "crates/runtime/src/config/subagent_limits.rs",
    "crates/tui/src/tui/app.rs",
    "crates/tui/src/tui/app/init.rs",
    "scripts/export-design-tokens.py",
    "vendor/codewhale-design/tokens.json",
    "telemetry-ingest/src/schema.ts",
    ".github/workflows/web.yml",
    ".github/workflows/main-landing.yml",
    ...docsMapSources,
    ...featureDocSources,
    ...matrixSources,
  ]),
];
const webVerdicts = classifyLandingWeb(mustTriggerWebGates);
for (const target of mustTriggerWebGates) {
  assert.equal(webVerdicts.get(target), "true", `${target} feeds the website or its tests and must trigger landing web gates`);
}
const nonWebPaths = [
  "crates/core/src/lib.rs",
  "crates/engine/src/core/engine/turn_loop.rs",
  "crates/tui/src/main.rs",
  "scripts/sync-changelog.sh",
  ".github/workflows/ci.yml",
  "packaging/aur/PKGBUILD.in",
];
const nonWebVerdicts = classifyLandingWeb(nonWebPaths);
for (const target of nonWebPaths) {
  assert.equal(nonWebVerdicts.get(target), "false", `${target} is unrelated to the website and must skip landing web gates`);
}
console.log(`Landing web gate path filter OK: ${mustTriggerWebGates.length} web inputs trigger, ${nonWebPaths.length} unrelated paths skip.`);

const webWorkflow = read(".github/workflows/web.yml");
const webTriggerBlock = webWorkflow.slice(
  webWorkflow.indexOf("on:\n"),
  webWorkflow.indexOf("\n\npermissions:"),
);
assert.match(webTriggerBlock, /^on:\n  workflow_dispatch:(?:\n    .*)*$/, "web.yml must stay workflow_dispatch-only");
assert.doesNotMatch(jobBlock(webWorkflow, "lint"), /^    if:/m, "web.yml lint job must run unconditionally on dispatch");
const webDeployBlock = jobBlock(webWorkflow, "deploy");
assert.match(webDeployBlock, /^    needs: lint$/m);
assert.equal(
  evaluate(jobIf(webWorkflow, "deploy"), {
    github: { event_name: "workflow_dispatch", ref: "refs/heads/main" },
  }),
  true,
);
assert.equal(
  evaluate(jobIf(webWorkflow, "deploy"), {
    github: { event_name: "push", ref: "refs/heads/main" },
  }),
  false,
);
assert.equal(
  evaluate(jobIf(webWorkflow, "deploy"), {
    github: { event_name: "workflow_dispatch", ref: "refs/heads/release" },
  }),
  false,
);
assert.match(webDeployBlock, /^    concurrency:\n      group: deploy-codewhale-web\n      cancel-in-progress: false$/m);
assert.match(webDeployBlock, /ref: \$\{\{ github\.sha \}\}\n\s+fetch-depth: 0/);
assert.ok(webDeployBlock.indexOf("actions/checkout@") < webDeployBlock.indexOf("Verify expected commit"));
assert.ok(webDeployBlock.indexOf("Verify expected commit") < webDeployBlock.indexOf("actions/setup-node@"));
assert.match(webDeployBlock, /run: npm run check:deploy-env\n/);
assert.match(webDeployBlock, /run: npm run deploy\n/);
assert.doesNotMatch(webDeployBlock, /npm run build/);
assert.match(webDeployBlock, /run: npm run check:deployed-facts -- --expected-revision "\$GITHUB_SHA"/);
const webRefreshStep = namedStep(webDeployBlock, "Refresh published release facts");
assert.match(webRefreshStep, /CLOUDFLARE_API_TOKEN: ''/);
assert.match(webRefreshStep, /node scripts\/sync-latest-release\.mjs/);
assert.ok(
  webDeployBlock.indexOf("Refresh published release facts") < webDeployBlock.indexOf("run: npm run deploy\n"),
  "web.yml deploy must sync the published release record before building the OpenNext bundle",
);

const releaseWebDeploy = jobBlock(release, "web_deploy");
assert.match(releaseWebDeploy, /^    needs: \[npm, release, resolve\]$/m);
assert.equal(jobTimeout(release, "web_deploy"), 45);
assert.match(
  releaseWebDeploy,
  /^    permissions:\n      actions: write\n      contents: read\n    steps:/m,
  "release web_deploy needs only actions: write and contents: read",
);
assert.doesNotMatch(
  releaseWebDeploy,
  /secrets\.|CLOUDFLARE_|contents:\s*write|packages:\s*write|id-token:\s*write|set -x/,
  "release web_deploy must hold no Cloudflare or release secrets and no extra write scopes",
);
assert.match(
  releaseWebDeploy,
  /^    concurrency:\n      group: release-web-deploy-\$\{\{ needs\.resolve\.outputs\.tag \}\}\n      cancel-in-progress: false$/m,
);
const webDeployGuard = jobIf(release, "web_deploy").replace(/^\$\{\{\s*(.*?)\s*\}\}$/, "$1");
const webDeployRuns = ({
  repo = "codewhale-hq/Codewhale",
  ref = "refs/tags/v1.2.3",
  prerelease = "false",
  release: rel = "success",
  npm = "success",
  isCancelled = false,
} = {}) =>
  evaluate(webDeployGuard, {
    cancelled: () => isCancelled,
    format: (template, ...args) => template.replace(/\{(\d+)\}/g, (_, i) => args[Number(i)]),
    github: { repository: repo, ref },
    needs: { release: { result: rel }, npm: { result: npm }, resolve: { outputs: { tag: "v1.2.3", prerelease } } },
  });
assert.equal(webDeployRuns(), true, "release website deploy must run for a stable release of this repository");
assert.equal(webDeployRuns({ repo: "someone/Codewhale" }), false, "a fork must never trigger the website deploy");
assert.equal(webDeployRuns({ prerelease: "true" }), false, "a prerelease must never trigger the website deploy");
assert.equal(webDeployRuns({ ref: "refs/heads/main" }), false, "a branch ref must never trigger the website deploy");
assert.equal(webDeployRuns({ ref: "refs/tags/v9.9.9" }), false, "a mismatched tag ref must never trigger the website deploy");
assert.equal(webDeployRuns({ release: "failure" }), false, "website deploy requires a successful GitHub Release job");
assert.equal(webDeployRuns({ npm: "failure" }), false, "website deploy requires a successful npm job");
assert.equal(webDeployRuns({ isCancelled: true }), false, "cancelled runs must not trigger the website deploy");

const webDispatchStep = namedStep(releaseWebDeploy, "Dispatch web.yml on main and wait for deploy");
const webLiveVerifyStep = namedStep(releaseWebDeploy, "Verify live site names the released version");
assert.ok(
  releaseWebDeploy.indexOf("      - name: Dispatch web.yml on main and wait for deploy\n") <
    releaseWebDeploy.indexOf("      - name: Verify live site names the released version\n"),
  "live site check must follow the web.yml deploy wait",
);
assert.doesNotMatch(webDispatchStep.split("run: |")[1], /\$\{\{/, "dispatch script must pass workflow values via env");
assert.match(webDispatchStep, /gh workflow run web\.yml --repo "\$\{GITHUB_REPOSITORY\}" --ref main -f expected_sha="\$\{main_sha\}"/);
assert.match(webDispatchStep, /compare\/\$\{RELEASE_SHA\}\.\.\.\$\{main_sha\}/);
assert.match(
  webDispatchStep,
  /\.name == "Lint & Type Check" and \.conclusion == "success"[\s\S]*\.name == "Deploy to Cloudflare" and \.conclusion == "success"/,
);
assert.doesNotMatch(webLiveVerifyStep.split("run: |")[1], /\$\{\{/, "live version check must pass VERSION via env");
assert.match(webLiveVerifyStep, /VERSION: \$\{\{ needs\.resolve\.outputs\.version \}\}/);
assert.match(webLiveVerifyStep, /expected="Version \$\{VERSION\} is released"/);
assert.match(webLiveVerifyStep, /https:\/\/codewhale\.net\/en/);
assert.match(webLiveVerifyStep, /grep -Fq "\$\{expected\}"/);
assert.match(webLiveVerifyStep, /for attempt in \$\(seq 1 24\); do/);
assert.match(webLiveVerifyStep, /exit 1\s*$/);

const catalogRefresh = read(".github/workflows/catalog-refresh.yml");
const discoverStep = namedStep(catalogRefresh, "Propose new models, re-lock and render");
assert.match(
  discoverStep,
  /run: \|\n\s+set -euo pipefail\n[\s\S]*seed discover[\s\S]*\| tee /,
  "catalog-refresh must enable pipefail before piping seed discover into tee",
);

console.log(
  "Workflow contracts OK: 6-target switched-off-by-default nightly and exact-head 8-target/38-asset release candidate.",
);
