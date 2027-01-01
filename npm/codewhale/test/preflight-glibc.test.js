const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const test = require("node:test");
const { detectBinaryRequiredGlibc } = require("../scripts/preflight-glibc");

function fixture(t, write) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "codewhale-glibc-"));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const file = path.join(dir, "codewhale");
  const fd = fs.openSync(file, "w");
  try {
    write((text, offset) => fs.writeSync(fd, text, offset, "latin1"));
  } finally {
    fs.closeSync(fd);
  }
  return detectBinaryRequiredGlibc(file);
}

test("glibc scan finds versions crossing read boundaries and at EOF", (t) => {
  const block = 1024 * 1024;
  for (const split of [1, 6, 8, 9, 10, 11, 12, 64]) {
    assert.deepEqual(fixture(t, (put) => {
      put("GLIBC_2.9\0GLIBC_PRIVATE\0", 0);
      put("GLIBC_2.38.11\0", block - split);
      put("GLIBC_2.38.9", block * 2);
    }), [2, 38, 11]);
  }
});

test("glibc scan accepts a binary larger than the Node 22 string limit", (t) => {
  assert.deepEqual(fixture(t, (put) => {
    put("GLIBC_2.17", 0);
    put("GLIBC_2.39", 512 * 1024 * 1024);
  }), [2, 39, 0]);
});

test("glibc scan ignores empty files and incomplete version names", (t) => {
  assert.equal(fixture(t, () => {}), null);
  assert.equal(fixture(t, (put) => put("GLIBC_\0GLIBC_3.\0GLIBCXX_3.4", 0)), null);
});
