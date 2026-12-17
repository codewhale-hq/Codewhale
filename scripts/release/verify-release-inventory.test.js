#!/usr/bin/env node

const assert = require("node:assert/strict");
const crypto = require("node:crypto");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const test = require("node:test");

const { allReleaseAssetNames, CHECKSUM_MANIFEST, CHECKSUM_SIGNATURE } = require("../../npm/codewhale/scripts/artifacts");
const compiledHosts = require("../../npm/codewhale/scripts/compiled-hosts");
const { run } = require("./verify-release-inventory");

const REPO = "codewhale-hq/CodeWhale";
const TAG = "v0.10.1";

function escapeRegExp(value) {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function localAssets(t) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "cw-release-inventory-"));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  for (const [index, name] of allReleaseAssetNames().entries()) fs.writeFileSync(path.join(dir, name), "x".repeat(index + 1));
  return dir;
}

function uploaded(names, sizeOf = (index) => index + 1) {
  return names.map((name, index) => ({ name, state: "uploaded", size: sizeOf(index),
    digest: `sha256:${crypto.hash("sha256", "x".repeat(sizeOf(index)))}` }));
}

/** A gh double over one repository's releases; records every call. */
function fakeGh(releases, { manifest = "", pages = [releases] } = {}) {
  const calls = [];
  const gh = (args) => {
    calls.push(args.join(" "));
    if (args[0] === "release" && args[1] === "download") return manifest;
    const [, method, endpoint] = args[1] === "-X" ? [null, args[2], args[3]] : [null, "GET", args[1]];
    if (method === "PATCH") {
      const id = Number(endpoint.split("/").pop());
      for (const release of releases) if (release.id === id) release.draft = false;
      return "{}";
    }
    if (endpoint.startsWith(`repos/${REPO}/releases/tags/`)) {
      const found = releases.find((release) => release.tag_name === TAG && !release.draft);
      if (!found) throw new Error("gh api failed: HTTP 404");
      return JSON.stringify(found);
    }
    if (endpoint.startsWith(`repos/${REPO}/releases?`)) {
      assert.ok(args.includes("--paginate") && args.includes("--slurp"));
      return JSON.stringify(pages);
    }
    throw new Error(`unexpected gh call: ${args.join(" ")}`);
  };
  return { gh, calls };
}

test("a complete draft is published at once, only after its inventory verifies", (t) => {
  const dir = localAssets(t);
  const releases = [{ id: 7, tag_name: TAG, draft: true, assets: uploaded(allReleaseAssetNames()) }];
  const { gh, calls } = fakeGh(releases);
  run(["--draft", "--asset-dir", dir, "--publish", REPO, TAG], gh, () => {});
  assert.equal(releases[0].draft, false);
  const patch = calls.findIndex((call) => call.startsWith("api -X PATCH"));
  assert.ok(patch > 0, "publishing follows the draft lookup");
  assert.equal(calls[patch], `api -X PATCH repos/${REPO}/releases/7 -F draft=false`);
});

test("a partial, unfinished or resized draft is never published", (t) => {
  const dir = localAssets(t);
  const names = allReleaseAssetNames();
  const cases = [
    ["missing", uploaded(names.slice(0, -1)), /missing: /],
    ["starter", uploaded(names).map((asset, index) => (index === 3 ? { ...asset, state: "starter" } : asset)), /not fully uploaded/],
    ["size", uploaded(names, () => 1), /bytes; the verified local asset has/],
    ["unexpected", [...uploaded(names), { name: "stray.txt", state: "uploaded", size: 1 }], /unexpected: stray\.txt/],
  ];
  for (const [label, assets, message] of cases) {
    const releases = [{ id: 7, tag_name: TAG, draft: true, assets }];
    const { gh, calls } = fakeGh(releases);
    assert.throws(() => run(["--draft", "--asset-dir", dir, "--publish", REPO, TAG], gh, () => {}), message, label);
    assert.equal(releases[0].draft, true, label);
    assert.equal(calls.some((call) => call.includes("PATCH")), false, label);
  }
});

test("zero or several drafts for the tag need a maintainer, not a guess", () => {
  for (const drafts of [[], [1, 2]]) {
    const releases = drafts.map((id) => ({ id, tag_name: TAG, draft: true, assets: uploaded(allReleaseAssetNames()) }));
    const { gh } = fakeGh(releases);
    assert.throws(() => run(["--draft", REPO, TAG], gh, () => {}), /Expected exactly one draft release/);
  }
});

test("republish derives only from a release carrying exactly its own checksum manifest", () => {
  const names = ["codewhale-linux-x64", "codewhale-macos-arm64"];
  const manifest = names.map((name, index) => `${crypto.hash("sha256", "x".repeat(index + 1))}  ${name}`).join("\n");
  const complete = [{ id: 3, tag_name: TAG, draft: false, assets: uploaded([...names, CHECKSUM_MANIFEST]) }];
  assert.doesNotThrow(() => run(["--manifest", REPO, TAG], fakeGh(complete, { manifest }).gh, () => {}));
  const partial = [{ id: 3, tag_name: TAG, draft: false, assets: uploaded([names[0], CHECKSUM_MANIFEST]) }];
  assert.throws(() => run(["--manifest", REPO, TAG], fakeGh(partial, { manifest }).gh, () => {}), /missing: codewhale-macos-arm64/);
});

test("usage refuses publish without draft and manifest with a local directory", () => {
  assert.throws(() => run(["--publish", REPO, TAG], () => "[]", () => {}), /Usage/);
  assert.throws(() => run(["--draft", "--publish", REPO, TAG], () => "[]", () => {}), /Usage/);
  assert.throws(() => run(["--manifest", "--asset-dir", "x", REPO, TAG], () => "[]", () => {}), /Usage/);
});

test("same-size stale bytes and missing digests cannot publish a draft", (t) => {
  const dir = localAssets(t);
  for (const digest of [`sha256:${crypto.hash("sha256", "y")}`, null]) {
    const assets = uploaded(allReleaseAssetNames());
    assets[0].digest = digest;
    const releases = [{ id: 7, tag_name: TAG, draft: true, assets }];
    const { gh, calls } = fakeGh(releases);
    assert.throws(() => run(["--draft", "--asset-dir", dir, "--publish", REPO, TAG], gh, () => {}), /SHA-256 digest/);
    assert.equal(releases[0].draft, true);
    assert.equal(calls.some((call) => call.includes("PATCH")), false);
  }
});

test("drafts beyond the first release page are verified and duplicates refused", (t) => {
  const dir = localAssets(t);
  const draft = { id: 7, tag_name: TAG, draft: true, assets: uploaded(allReleaseAssetNames()) };
  const older = Array.from({ length: 100 }, (_, id) => ({ id: 100 + id, tag_name: `v0.9.${id}`, draft: false }));
  const { gh } = fakeGh([draft], { pages: [older, [draft]] });
  run(["--draft", "--asset-dir", dir, "--publish", REPO, TAG], gh, () => {});
  assert.equal(draft.draft, false);
  draft.draft = true;
  const duplicate = { ...draft, id: 8 };
  const second = fakeGh([draft, duplicate], { pages: [[draft], [duplicate]] });
  assert.throws(() => run(["--draft", "--asset-dir", dir, "--publish", REPO, TAG], second.gh, () => {}), /found 2/);
  assert.equal(second.calls.some((call) => call.includes("PATCH")), false);
});

function uploadedFromDir(dir, names) {
  return names.map((name) => {
    const bytes = fs.readFileSync(path.join(dir, name));
    return {
      name,
      state: "uploaded",
      size: bytes.length,
      digest: `sha256:${crypto.hash("sha256", bytes)}`,
    };
  });
}

function stageCompiledHostCatalog(dir, version = "0.10.1") {
  const target = "linux-x64";
  const names = compiledHosts.names(target);
  const payloads = {
    [names.binary]: Buffer.from("tested-image"),
    [names.notices]: Buffer.from("notices-fixture"),
    [names.source]: Buffer.from("source-fixture"),
  };
  const source = "b".repeat(40);
  const bundle = "a".repeat(64);
  const catalog = {
    schema: 1,
    version,
    source_sha: source,
    bundle_sha256: bundle,
    hosts: [
      {
        target,
        asset: names.binary,
        sha256: compiledHosts.sha256(payloads[names.binary]),
        notices_asset: names.notices,
        notices_sha256: compiledHosts.sha256(payloads[names.notices]),
        source_asset: names.source,
        source_sha256: compiledHosts.sha256(payloads[names.source]),
        runtime_version: "1.4.0",
        runtime_revision: "c".repeat(40),
        runtime_sha256: "d".repeat(64),
        webkit_revision: "e".repeat(40),
        bundle_sha256: bundle,
        source_commit: source,
        native_platform: compiledHosts.TARGETS[target][0],
        native_arch: compiledHosts.TARGETS[target][1],
        libc: "glibc",
        passed: compiledHosts.compiledMinimum(target),
        failed: 0,
        skipped: 0,
        test_log_sha256: "f".repeat(64),
        native_passed: compiledHosts.nativeMinimum(target),
        native_failed: 0,
        native_skipped: 0,
        native_log_sha256: "1".repeat(64),
        license_closure: "complete",
        relink_source: "complete",
      },
    ],
  };
  for (const [name, bytes] of Object.entries(payloads)) {
    fs.writeFileSync(path.join(dir, name), bytes);
  }
  fs.writeFileSync(path.join(dir, compiledHosts.HOST_CATALOG), JSON.stringify(catalog));
  return catalog;
}

test("missing remote signature fails verification when staged locally", (t) => {
  const dir = localAssets(t);
  fs.writeFileSync(path.join(dir, CHECKSUM_SIGNATURE), "signature-bytes");
  const releases = [{ id: 7, tag_name: TAG, draft: true, assets: uploadedFromDir(dir, allReleaseAssetNames()) }];
  const { gh, calls } = fakeGh(releases);
  assert.throws(
    () => run(["--draft", "--asset-dir", dir, "--publish", REPO, TAG], gh, () => {}),
    new RegExp(`missing: .*${escapeRegExp(CHECKSUM_SIGNATURE)}`),
  );
  assert.equal(releases[0].draft, true);
  assert.equal(calls.some((call) => call.includes("PATCH")), false);

  const signed = [{
    id: 8,
    tag_name: TAG,
    draft: true,
    assets: uploadedFromDir(dir, [...allReleaseAssetNames(), CHECKSUM_SIGNATURE]),
  }];
  run(["--draft", "--asset-dir", dir, "--publish", REPO, TAG], fakeGh(signed).gh, () => {});
  assert.equal(signed[0].draft, false);
});

test("missing remote compiled-host catalog fails verification when staged locally", (t) => {
  const dir = localAssets(t);
  const catalog = stageCompiledHostCatalog(dir);
  const releases = [{ id: 9, tag_name: TAG, draft: true, assets: uploadedFromDir(dir, allReleaseAssetNames()) }];
  const { gh, calls } = fakeGh(releases);
  assert.throws(
    () => run(["--draft", "--asset-dir", dir, "--publish", REPO, TAG], gh, () => {}),
    new RegExp(`missing: .*${escapeRegExp(compiledHosts.HOST_CATALOG)}`),
  );
  assert.equal(releases[0].draft, true);
  assert.equal(calls.some((call) => call.includes("PATCH")), false);

  const complete = [{
    id: 10,
    tag_name: TAG,
    draft: true,
    assets: uploadedFromDir(dir, allReleaseAssetNames(catalog)),
  }];
  run(["--draft", "--asset-dir", dir, "--publish", REPO, TAG], fakeGh(complete).gh, () => {});
  assert.equal(complete[0].draft, false);
});

test("unexpected remote signature fails verification when absent locally", (t) => {
  const dir = localAssets(t);
  const assets = [
    ...uploadedFromDir(dir, allReleaseAssetNames()),
    {
      name: CHECKSUM_SIGNATURE,
      state: "uploaded",
      size: 3,
      digest: `sha256:${crypto.hash("sha256", "sig")}`,
    },
  ];
  const releases = [{ id: 11, tag_name: TAG, draft: true, assets }];
  const { gh, calls } = fakeGh(releases);
  assert.throws(
    () => run(["--draft", "--asset-dir", dir, "--publish", REPO, TAG], gh, () => {}),
    new RegExp(`unexpected: .*${escapeRegExp(CHECKSUM_SIGNATURE)}`),
  );
  assert.equal(releases[0].draft, true);
  assert.equal(calls.some((call) => call.includes("PATCH")), false);
});

test("compiled-key signature verifier runs before draft publication and aborts on failure", (t) => {
  const dir = localAssets(t);
  fs.writeFileSync(path.join(dir, CHECKSUM_SIGNATURE), "signature-bytes");
  const releases = [{
    id: 12,
    tag_name: TAG,
    draft: true,
    assets: uploadedFromDir(dir, [...allReleaseAssetNames(), CHECKSUM_SIGNATURE]),
  }];
  const events = [];
  const { gh, calls } = fakeGh(releases);
  const trackingGh = (args) => {
    if (args.includes("PATCH")) events.push("patch");
    return gh(args);
  };
  const verifierCalls = [];
  run(
    ["--draft", "--asset-dir", dir, "--publish", "--verify-signature-bin", "/bin/fake-codewhale", REPO, TAG],
    trackingGh,
    () => {},
    (bin, args) => {
      events.push("verify");
      verifierCalls.push({ bin, args });
      return "Verified";
    },
  );
  assert.equal(releases[0].draft, false);
  assert.deepEqual(events, ["verify", "patch"]);
  assert.deepEqual(verifierCalls, [
    {
      bin: "/bin/fake-codewhale",
      args: [
        "update",
        "--verify-manifest",
        path.join(dir, CHECKSUM_MANIFEST),
        "--signature",
        path.join(dir, CHECKSUM_SIGNATURE),
        "--release-version",
        TAG,
      ],
    },
  ]);

  releases[0].draft = true;
  const failing = fakeGh(releases);
  assert.throws(
    () =>
      run(
        ["--draft", "--asset-dir", dir, "--publish", "--verify-signature-bin", "/bin/fake-codewhale", REPO, TAG],
        failing.gh,
        () => {},
        () => {
          const err = new Error("exit 1");
          err.stderr = "signature did not verify";
          throw err;
        },
      ),
    /Compiled-key signature verification failed for v0\.10\.1: signature did not verify/,
  );
  assert.equal(releases[0].draft, true);
  assert.equal(failing.calls.some((call) => call.includes("PATCH")), false);
  assert.equal(calls.some((call) => call.includes("PATCH")), true);
});

test("verify-signature-bin refuses unsigned drafts and missing asset-dir", (t) => {
  const dir = localAssets(t);
  const releases = [{ id: 13, tag_name: TAG, draft: true, assets: uploadedFromDir(dir, allReleaseAssetNames()) }];
  const { gh, calls } = fakeGh(releases);
  assert.throws(
    () =>
      run(
        ["--draft", "--asset-dir", dir, "--publish", "--verify-signature-bin", "/bin/fake-codewhale", REPO, TAG],
        gh,
        () => {},
      ),
    new RegExp(`Missing release signature ${escapeRegExp(CHECKSUM_SIGNATURE)}`),
  );
  assert.equal(releases[0].draft, true);
  assert.equal(calls.some((call) => call.includes("PATCH")), false);
  assert.throws(
    () => run(["--draft", "--verify-signature-bin", "/bin/fake-codewhale", REPO, TAG], () => "[]", () => {}),
    /Usage/,
  );
});
