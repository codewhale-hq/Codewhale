import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { closeSync, constants, fstatSync, openSync, mkdtempSync, rmdirSync, unlinkSync, readFileSync, readSync, realpathSync, writeSync } from "node:fs";
import { join, toNamespacedPath } from "node:path";
import { constants as os, tmpdir } from "node:os";
import { pathToFileURL } from "node:url";

const expected = JSON.parse(readFileSync(0, "utf8"));
const script = process.argv[1];
const witness = "\x1e" + expected.marker + "\x1f\n";
if (toNamespacedPath(realpathSync.native(script)) !== toNamespacedPath(script)) {
  throw new Error("skill companion path changed");
}

const fd = openSync(script, constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0) | (constants.O_NONBLOCK ?? 0));
let source;
try {
  if (!fstatSync(fd).isFile()) throw new Error("skill companion must be a regular file");
  const buffer = Buffer.alloc(expected.maxBytes + 1);
  let length = 0;
  while (length < buffer.length) {
    const count = readSync(fd, buffer, length, buffer.length - length, null);
    if (!count) break;
    length += count;
  }
  source = buffer.subarray(0, length);
  if (length > expected.maxBytes || createHash("sha256").update(source).digest("hex") !== expected.sha256) {
    throw new Error("skill companion contents changed");
  }
} finally {
  closeSync(fd);
}

if (expected.runtime === "node") {
  const { registerHooks } = await import("node:module");
  if (!registerHooks) throw new Error("verified .mjs skill launches require Node.js 22.15 or newer");
  const entry = pathToFileURL(script).href;
  process.execArgv.splice(0, 3);
  registerHooks({
    resolve(specifier, context, nextResolve) {
      if (!context.parentURL) {
        if (specifier !== entry) throw new Error("unexpected skill companion entry");
        return { url: entry, format: "module", shortCircuit: true };
      }
      return nextResolve(specifier, context);
    },
    load(url, context, nextLoad) {
      if (url !== entry) return nextLoad(url, context);
      writeSync(2, witness);
      return { format: "module", source, shortCircuit: true };
    },
  });
} else {
  function unlinkedFile(parent) {
    const directory = mkdtempSync(join(parent, ".codewhale-skill-"));
    const path = join(directory, "source");
    try {
      const file = openSync(path, "wx+", 0o600);
      try {
        unlinkSync(path);
        return file;
      } catch (error) {
        closeSync(file);
        throw error;
      }
    } finally {
      rmdirSync(directory);
    }
  }
  let file;
  try {
    file = unlinkedFile(tmpdir());
  } catch (error) {
    if (!["EACCES", "EPERM", "EROFS"].includes(error.code)) throw error;
    file = unlinkedFile(process.cwd());
  }
  let child;
  try {
    const header = Buffer.from("command printf '\\036" + expected.marker + "\\037\\n' >&2\n");
    const snapshot = Buffer.concat([header, source]);
    let offset = 0;
    while (offset < snapshot.length) {
      offset += writeSync(file, snapshot, offset, snapshot.length - offset, offset);
    }
    child = spawn(expected.executable, ["-c", ". /dev/fd/3", script, ...process.argv.slice(2)], {
      argv0: expected.runtime,
      stdio: ["ignore", "inherit", "inherit", file],
    });
  } finally {
    closeSync(file);
  }
  child.once("error", error => {
    process.stderr.write(error.message + "\n");
    process.exitCode = 1;
  });
  child.once("exit", (code, signal) => {
    process.exitCode = code ?? (128 + (os.signals[signal] ?? 0));
  });
}
