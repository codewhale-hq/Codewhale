import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { closeSync, constants, fstatSync, openSync, readFileSync, readSync, realpathSync, writeSync } from "node:fs";
import { toNamespacedPath } from "node:path";
import { constants as os } from "node:os";

const expected = JSON.parse(readFileSync(0, "utf8"));
const [argv0, interpreter, script, ...args] = process.argv.slice(1);
if (toNamespacedPath(realpathSync.native(script)) !== toNamespacedPath(script)) {
  throw new Error("skill companion path changed");
}

const fd = openSync(script, constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0) | (constants.O_NONBLOCK ?? 0));
try {
  if (!fstatSync(fd).isFile()) throw new Error("skill companion must be a regular file");
  const buffer = Buffer.alloc(expected.maxBytes + 1);
  let length = 0;
  while (length < buffer.length) {
    const count = readSync(fd, buffer, length, buffer.length - length, null);
    if (!count) break;
    length += count;
  }
  if (length > expected.maxBytes || createHash("sha256").update(buffer.subarray(0, length)).digest("hex") !== expected.sha256) {
    throw new Error("skill companion contents changed");
  }
} finally {
  closeSync(fd);
}

const child = spawn(interpreter, [script, ...args], { argv0, stdio: ["ignore", "pipe", "pipe"] });
child.once("error", error => {
  process.stderr.write(error.message + "\n");
  process.exitCode = 1;
});
child.once("spawn", () => {
  writeSync(2, "\x1e" + expected.marker + "\x1f\n");
  child.stdout.pipe(process.stdout);
  child.stderr.pipe(process.stderr);
});
child.once("exit", (code, signal) => {
  process.exitCode = code ?? (128 + (os.signals[signal] ?? 0));
});
