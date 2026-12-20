#!/usr/bin/env node

const crypto = require("crypto");
const fs = require("fs");
const fsp = require("fs/promises");
const https = require("https");
const os = require("os");
const path = require("path");
const zlib = require("zlib");
const { spawn } = require("child_process");

const repoRoot = path.resolve(__dirname, "..", "..");
const packageDir = path.join(repoRoot, "npm", "codewhale");
const prepareAssetsScript = path.join(
  repoRoot,
  "scripts",
  "release",
  "prepare-local-release-assets.js",
);
const CLEANUP_MAX_RETRIES = 8;
const CLEANUP_RETRY_DELAY_MS = 250;

function shellQuote(value) {
  return /\s/.test(value) ? JSON.stringify(value) : value;
}

const NPM_CLI_SCRIPTS = { npm: "npm-cli.js", npx: "npx-cli.js" };

function resolveWindowsNpmCli(
  command,
  nodePath = process.execPath,
  searchPath = process.env.Path || process.env.PATH || "",
  exists = fs.existsSync,
) {
  const directories = [path.win32.dirname(nodePath), ...searchPath.split(";").filter(Boolean)];
  for (const directory of directories) {
    const script = path.win32.join(directory, "node_modules", "npm", "bin", NPM_CLI_SCRIPTS[command]);
    if (exists(script)) {
      return script;
    }
  }
  throw new Error(`Could not find ${NPM_CLI_SCRIPTS[command]} beside Node or on PATH`);
}

function installedBinTargetPath(installDir, packageName, target) {
  return path.join(
    installDir,
    "node_modules",
    ...packageName.split("/"),
    ...target.split("/"),
  );
}

function installedBinCommand(installDir, packageName, command, target, args, options = {}) {
  const platform = options.platform || process.platform;
  if (platform === "win32") {
    return {
      file: options.nodePath || process.execPath,
      args: [installedBinTargetPath(installDir, packageName, target), ...args],
    };
  }
  const binDir = path.join(installDir, "node_modules", ".bin");
  return { file: path.join(binDir, command), args };
}

function runInstalledBin(installDir, packageName, command, target, args, options = {}) {
  const spec = installedBinCommand(installDir, packageName, command, target, args, options);
  return runCommand(spec.file, spec.args, options);
}

function runCommand(command, args, options = {}) {
  const cwd = options.cwd || repoRoot;
  console.log(`$ ${[command, ...args].map(shellQuote).join(" ")}`);
  const throughNode = process.platform === "win32" && Object.hasOwn(NPM_CLI_SCRIPTS, command);
  const file = throughNode ? process.execPath : command;
  const fileArgs = throughNode ? [resolveWindowsNpmCli(command), ...args] : args;
  const child = spawn(file, fileArgs, {
    cwd,
    env: {
      ...process.env,
      ...(options.env || {}),
    },
    encoding: "utf8",
    shell: false,
    stdio: options.capture ? ["ignore", "pipe", "pipe"] : "inherit",
    windowsHide: true,
  });

  if (!options.capture) {
    return new Promise((resolve, reject) => {
      child.once("error", reject);
      child.once("close", (status) => {
        if (status === 0) {
          resolve({ stdout: "", stderr: "" });
        } else {
          reject(new Error(`${command} exited with status ${status}`));
        }
      });
    });
  }

  let stdout = "";
  let stderr = "";
  child.stdout.setEncoding("utf8");
  child.stderr.setEncoding("utf8");
  child.stdout.on("data", (chunk) => {
    stdout += chunk;
  });
  child.stderr.on("data", (chunk) => {
    stderr += chunk;
  });
  return new Promise((resolve, reject) => {
    child.once("error", reject);
    child.once("close", (status) => {
      if (status === 0) {
        resolve({ stdout, stderr });
        return;
      }
      process.stdout.write(stdout);
      process.stderr.write(stderr);
      reject(new Error(`${command} exited with status ${status}`));
    });
  });
}

function derLen(length) {
  if (length < 0x80) return Buffer.from([length]);
  const bytes = [];
  let n = length;
  while (n > 0) {
    bytes.unshift(n & 0xff);
    n >>= 8;
  }
  return Buffer.from([0x80 | bytes.length, ...bytes]);
}

function derTag(tag, content) {
  return Buffer.concat([Buffer.from([tag]), derLen(content.length), content]);
}

function derSeq(...items) {
  return derTag(0x30, Buffer.concat(items));
}

function derSet(...items) {
  return derTag(0x31, Buffer.concat(items));
}

function derOid(bytes) {
  return derTag(0x06, Buffer.from(bytes));
}

function derInt(bytes) {
  let buf = Buffer.from(bytes);
  let start = 0;
  while (start < buf.length - 1 && buf[start] === 0) {
    start += 1;
  }
  buf = buf.subarray(start);
  return derTag(0x02, buf[0] & 0x80 ? Buffer.concat([Buffer.from([0]), buf]) : buf);
}

function derBitString(bytes) {
  return derTag(0x03, Buffer.concat([Buffer.from([0x00]), bytes]));
}

function derUtcTime(date) {
  const pad = (n) => String(n).padStart(2, "0");
  const s =
    String(date.getUTCFullYear()).slice(-2) +
    pad(date.getUTCMonth() + 1) +
    pad(date.getUTCDate()) +
    pad(date.getUTCHours()) +
    pad(date.getUTCMinutes()) +
    pad(date.getUTCSeconds()) +
    "Z";
  return derTag(0x17, Buffer.from(s, "ascii"));
}

async function createLoopbackCertificate(certDir) {
  const { privateKey, publicKey } = crypto.generateKeyPairSync("ec", { namedCurve: "prime256v1" });
  const spki = publicKey.export({ type: "spki", format: "der" });
  const sigAlg = derSeq(derOid([0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02]));
  const name = derSeq(
    derSet(derSeq(derOid([0x55, 0x04, 0x03]), derTag(0x0c, Buffer.from("127.0.0.1", "utf8")))),
  );
  const now = new Date();
  const later = new Date(now.getTime() + 24 * 60 * 60 * 1000);
  const basicConstraints = derSeq(
    derOid([0x55, 0x1d, 0x13]),
    Buffer.from([0x01, 0x01, 0xff]),
    derTag(0x04, derSeq(Buffer.from([0x01, 0x01, 0xff]))),
  );
  const subjectAltName = derSeq(
    derOid([0x55, 0x1d, 0x11]),
    derTag(0x04, derSeq(derTag(0x87, Buffer.from([127, 0, 0, 1])))),
  );
  const tbs = derSeq(
    derTag(0xa0, derInt([0x02])),
    derInt(crypto.randomBytes(8)),
    sigAlg,
    name,
    derSeq(derUtcTime(now), derUtcTime(later)),
    name,
    spki,
    derTag(0xa3, derSeq(basicConstraints, subjectAltName)),
  );
  const sig = crypto.sign("sha256", tbs, privateKey);
  const certDer = derSeq(tbs, sigAlg, derBitString(sig));
  const b64 = certDer.toString("base64").match(/.{1,64}/g).join("\n");
  const certPem = `-----BEGIN CERTIFICATE-----\n${b64}\n-----END CERTIFICATE-----\n`;
  const keyPem = privateKey.export({ type: "pkcs8", format: "pem" });
  const caPath = path.join(certDir, "smoke-ca.pem");
  await fsp.writeFile(caPath, certPem, "utf8");
  return { cert: certPem, key: keyPem, caPath };
}

async function serveDirectory(root, certDir) {
  const tls = await createLoopbackCertificate(certDir);
  const server = https.createServer({ key: tls.key, cert: tls.cert }, async (request, response) => {
    try {
      const requestUrl = new URL(request.url || "/", "https://127.0.0.1");
      const decodedPath = decodeURIComponent(requestUrl.pathname);
      const filePath = path.resolve(root, `.${decodedPath}`);
      const relative = path.relative(root, filePath);
      if (relative.startsWith("..") || path.isAbsolute(relative)) {
        response.writeHead(403);
        response.end("forbidden");
        return;
      }

      const fileStat = await fsp.stat(filePath);
      if (!fileStat.isFile()) {
        response.writeHead(404);
        response.end("not found");
        return;
      }

      response.writeHead(200, {
        "Content-Length": fileStat.size,
        "Content-Type": "application/octet-stream",
      });
      fs.createReadStream(filePath).pipe(response);
    } catch (error) {
      response.writeHead(error && error.code === "ENOENT" ? 404 : 500);
      response.end(error && error.message ? error.message : "not found");
    }
  });

  return new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      resolve({
        baseUrl: `https://127.0.0.1:${address.port}/`,
        caPath: tls.caPath,
        server,
      });
    });
  });
}

function validatePackFilename(filename, rawStdout) {
  if (typeof filename !== "string") {
    throw new Error(`npm pack metadata did not include a string filename: ${rawStdout}`);
  }
  const normalized = filename.trim();
  if (
    !normalized ||
    normalized !== filename ||
    normalized.startsWith("-") ||
    normalized.includes("..") ||
    !/^[A-Za-z0-9._@-]+\.tgz$/.test(normalized) ||
    path.basename(normalized) !== normalized
  ) {
    throw new Error(`npm pack returned an unsafe tarball filename: ${JSON.stringify(filename)}`);
  }
  return normalized;
}

function parsePackJson(stdout) {
  const trimmed = String(stdout || "").trim();
  if (!trimmed) {
    throw new Error("npm pack did not return package metadata");
  }
  const parsed = JSON.parse(trimmed);
  let entry;
  if (Array.isArray(parsed)) {
    if (
      parsed.length !== 1 ||
      !parsed[0] ||
      typeof parsed[0] !== "object" ||
      Array.isArray(parsed[0])
    ) {
      throw new Error(`npm pack metadata array must contain exactly one package entry: ${trimmed}`);
    }
    entry = parsed[0];
  } else if (parsed && typeof parsed === "object") {
    if (
      Object.prototype.hasOwnProperty.call(parsed, "filename") &&
      (typeof parsed.filename !== "object" || parsed.filename === null)
    ) {
      entry = parsed;
    } else {
      const keys = Object.keys(parsed);
      if (keys.length !== 1) {
        throw new Error(
          `npm pack metadata object must contain exactly one package entry: ${trimmed}`,
        );
      }
      const candidate = parsed[keys[0]];
      if (!candidate || typeof candidate !== "object" || Array.isArray(candidate)) {
        throw new Error(`npm pack metadata entry for ${keys[0]} is not an object: ${trimmed}`);
      }
      entry = candidate;
    }
  } else {
    throw new Error(`npm pack metadata had unexpected shape: ${trimmed}`);
  }
  if (!Object.prototype.hasOwnProperty.call(entry, "filename")) {
    throw new Error(`npm pack metadata did not include a filename: ${trimmed}`);
  }
  return validatePackFilename(entry.filename, trimmed);
}

function readTarString(header, start, length) {
  const slice = header.subarray(start, start + length);
  const zero = slice.indexOf(0);
  return slice.subarray(0, zero === -1 ? slice.length : zero).toString("utf8");
}

function parseTarNumber(header, start, length) {
  if (header[start] & 0x80) {
    let value = 0;
    for (let index = 1; index < length; index += 1) {
      value = value * 256 + header[start + index];
    }
    return value;
  }
  const raw = readTarString(header, start, length).trim();
  if (!raw) {
    return 0;
  }
  if (!/^[0-7]+$/.test(raw)) {
    throw new Error(`Invalid tar numeric header field: ${JSON.stringify(raw)}`);
  }
  const parsed = Number.parseInt(raw, 8);
  if (!Number.isFinite(parsed) || parsed < 0) {
    throw new Error(`Invalid tar numeric header field: ${JSON.stringify(raw)}`);
  }
  return parsed;
}

function parsePaxPath(data) {
  let offset = 0;
  while (offset < data.length) {
    const space = data.indexOf(0x20, offset);
    if (space === -1) break;
    const lenStr = data.subarray(offset, space).toString("ascii");
    if (!/^\d+$/.test(lenStr)) break;
    const recordLength = Number.parseInt(lenStr, 10);
    const recordEnd = offset + recordLength;
    if (
      !Number.isFinite(recordLength) ||
      recordLength <= space - offset + 1 ||
      recordEnd > data.length ||
      data[recordEnd - 1] !== 0x0a
    ) {
      break;
    }
    const record = data.subarray(space + 1, recordEnd - 1).toString("utf8");
    const eq = record.indexOf("=");
    if (eq !== -1 && record.slice(0, eq) === "path") {
      return record.slice(eq + 1);
    }
    offset = recordEnd;
  }
  return null;
}

async function readTarballEntries(tarballPath) {
  const compressed = await fsp.readFile(tarballPath);
  const tar = zlib.gunzipSync(compressed);
  const entries = new Map();
  let offset = 0;
  let paxPath = null;
  let gnuLongName = null;

  while (offset + 512 <= tar.length) {
    const header = tar.subarray(offset, offset + 512);
    if (header.every((byte) => byte === 0)) {
      break;
    }
    const name = readTarString(header, 0, 100);
    const mode = parseTarNumber(header, 100, 8);
    const size = parseTarNumber(header, 124, 12);
    const typeflag = String.fromCharCode(header[156]);
    const magic = readTarString(header, 257, 6);
    const prefix = readTarString(header, 345, 155);
    const dataStart = offset + 512;
    const dataEnd = dataStart + size;
    if (dataEnd > tar.length) {
      throw new Error(`Truncated tar entry ${name} in ${tarballPath}`);
    }
    const data = tar.subarray(dataStart, dataEnd);
    const nextOffset = dataStart + Math.ceil(size / 512) * 512;

    if (typeflag === "x") {
      const parsedPath = parsePaxPath(data);
      if (parsedPath) paxPath = parsedPath;
    } else if (typeflag === "L") {
      gnuLongName = data.toString("utf8").replace(/\0+$/, "");
    } else if (typeflag !== "g") {
      const rawPath =
        paxPath ||
        gnuLongName ||
        (magic.startsWith("ustar") && prefix ? `${prefix}/${name}` : name);
      paxPath = null;
      gnuLongName = null;
      const entryPath = path.posix
        .normalize(rawPath.replace(/\\/g, "/"))
        .replace(/^(?:\.\/)+/, "");
      if (typeflag === "0" || typeflag === "\0") {
        entries.set(entryPath, {
          path: entryPath,
          mode,
          content: Buffer.from(data),
        });
      } else {
        entries.delete(entryPath);
      }
    }
    offset = nextOffset;
  }
  return entries;
}

function normalizeBinMap(pkgJson) {
  const pkgName = typeof pkgJson.name === "string" ? pkgJson.name.trim() : "";
  if (!pkgName) {
    throw new Error("Packed package.json is missing a valid name");
  }
  const rawBin = pkgJson.bin;
  const pairs = [];
  if (typeof rawBin === "string") {
    const unscoped = pkgName.includes("/") ? pkgName.split("/").pop() : pkgName;
    pairs.push([unscoped, rawBin]);
  } else if (rawBin && typeof rawBin === "object" && !Array.isArray(rawBin)) {
    for (const [command, target] of Object.entries(rawBin)) {
      pairs.push([command, target]);
    }
  } else {
    throw new Error("Packed package.json does not declare any bin entries");
  }
  if (pairs.length === 0) {
    throw new Error("Packed package.json declares an empty bin map");
  }

  const binMap = new Map();
  for (const [command, rawTarget] of pairs) {
    if (
      typeof command !== "string" ||
      !command.trim() ||
      command.trim() !== command ||
      command.startsWith("-") ||
      command.includes("..") ||
      !/^[A-Za-z0-9._@-]+$/.test(command)
    ) {
      throw new Error(`Invalid bin command name in package.json: ${JSON.stringify(command)}`);
    }
    if (typeof rawTarget !== "string" || !rawTarget.trim() || rawTarget.includes("\0")) {
      throw new Error(
        `Invalid bin target for command ${command} in package.json: ${JSON.stringify(rawTarget)}`,
      );
    }
    const normalized = path.posix.normalize(rawTarget.trim().replace(/\\/g, "/"));
    if (
      !normalized ||
      normalized === "." ||
      normalized === ".." ||
      normalized.startsWith("../") ||
      normalized.startsWith("/")
    ) {
      throw new Error(
        `Unsafe bin target path for command ${command} in package.json: ${JSON.stringify(rawTarget)}`,
      );
    }
    binMap.set(command, normalized);
  }
  return binMap;
}

async function verifyTarballArchive(tarballPath, options = {}) {
  const requirePosixExecutable =
    options.requirePosixExecutable !== undefined
      ? options.requirePosixExecutable
      : process.platform !== "win32";
  const entries = await readTarballEntries(tarballPath);
  const pkgEntry = entries.get("package/package.json");
  if (!pkgEntry) {
    throw new Error(`Packed tarball ${tarballPath} is missing package/package.json`);
  }
  const pkgJson = JSON.parse(pkgEntry.content.toString("utf8"));
  const binMap = normalizeBinMap(pkgJson);

  for (const [command, target] of binMap.entries()) {
    const archivePath = `package/${target}`;
    const entry = entries.get(archivePath);
    if (!entry) {
      throw new Error(
        `Declared bin '${command}' target '${target}' is missing from packed tarball (${archivePath})`,
      );
    }
    if (requirePosixExecutable && (entry.mode & 0o100) === 0) {
      throw new Error(
        `Declared bin '${command}' target '${archivePath}' is not executable in packed tarball (mode 0o${entry.mode.toString(8)})`,
      );
    }
  }

  const expectedBinaryVersion =
    typeof pkgJson.codewhaleBinaryVersion === "string" && pkgJson.codewhaleBinaryVersion.trim()
      ? pkgJson.codewhaleBinaryVersion.trim()
      : typeof pkgJson.version === "string"
        ? pkgJson.version.trim()
        : "";

  return {
    packageName: pkgJson.name,
    packageVersion: pkgJson.version,
    expectedBinaryVersion,
    binMap,
    entries,
  };
}

function installedBinShimPath(installDir, command) {
  const binDir = path.join(installDir, "node_modules", ".bin");
  return process.platform === "win32"
    ? path.join(binDir, `${command}.cmd`)
    : path.join(binDir, command);
}

async function packPackage(targetPackageDir, packDir, env = {}) {
  await fsp.mkdir(packDir, { recursive: true });
  const pack = await runCommand(
    "npm",
    ["pack", "--json", "--pack-destination", packDir],
    {
      capture: true,
      cwd: targetPackageDir,
      env,
    },
  );
  const filename = parsePackJson(pack.stdout);
  const tarballPath = path.join(packDir, filename);
  const stat = await fsp.stat(tarballPath);
  if (!stat.isFile()) {
    throw new Error(`Packed tarball is not a file: ${tarballPath}`);
  }
  return tarballPath;
}

async function verifyPackedTarball(tarballPath, options = {}) {
  const archive = await verifyTarballArchive(tarballPath, options);
  const env = options.env || {};
  const runEnv = {
    ...env,
    CODEWHALE_FORCE_DOWNLOAD: "0",
    DEEPSEEK_TUI_FORCE_DOWNLOAD: "0",
    DEEPSEEK_FORCE_DOWNLOAD: "0",
  };
  const ownsInstallDir = !options.installDir;
  const installDir =
    options.installDir ||
    (await fsp.mkdtemp(path.join(os.tmpdir(), "codewhale-npm-verify-install-")));
  const keepTemp = Boolean(options.keepTemp);

  try {
    await fsp.mkdir(installDir, { recursive: true });
    await runCommand("npm", ["init", "-y"], { cwd: installDir, capture: true });
    await runCommand("npm", ["install", "--no-audit", "--no-fund", tarballPath], {
      cwd: installDir,
      env,
    });

    const versions = {};
    for (const [command, target] of archive.binMap.entries()) {
      const installedTarget = installedBinTargetPath(installDir, archive.packageName, target);
      const targetStat = await fsp.stat(installedTarget);
      if (!targetStat.isFile()) {
        throw new Error(`Installed bin target for '${command}' is not a file: ${installedTarget}`);
      }
      if (process.platform !== "win32" && (targetStat.mode & 0o111) === 0) {
        throw new Error(
          `Installed bin target for '${command}' is not executable: ${installedTarget}`,
        );
      }

      const binShim = installedBinShimPath(installDir, command);
      await fsp.access(
        binShim,
        process.platform === "win32" ? fs.constants.F_OK : fs.constants.X_OK,
      );
      const result = await runInstalledBin(
        installDir,
        archive.packageName,
        command,
        target,
        ["--version"],
        {
          capture: true,
          cwd: installDir,
          env: runEnv,
        },
      );
      const combined = `${result.stdout}\n${result.stderr}`;
      if (!result.stdout.trim()) {
        throw new Error(`Installed bin '${command} --version' produced empty stdout`);
      }
      if (
        combined.includes("binary: not installed") ||
        combined.includes("binary: unavailable (expected v") ||
        combined.includes("native binary unavailable")
      ) {
        throw new Error(
          `Installed bin '${command} --version' fell back to missing-binary wrapper output:\n${combined}`,
        );
      }
      const reportedVersion = result.stdout.trim().match(/^(?:\S+[ \t]+)?v?(\d\S*)/)?.[1];
      if (archive.expectedBinaryVersion && reportedVersion !== archive.expectedBinaryVersion) {
        throw new Error(
          `Installed bin '${command} --version' output ${JSON.stringify(result.stdout.trim())} did not match expected version ${archive.expectedBinaryVersion}`,
        );
      }
      versions[command] = result.stdout.trim();
    }

    if (typeof options.afterInstall === "function") {
      await options.afterInstall(installDir, archive);
    }

    return {
      tarballPath,
      packageName: archive.packageName,
      packageVersion: archive.packageVersion,
      binCommands: Array.from(archive.binMap.keys()),
      versions,
    };
  } finally {
    if (ownsInstallDir && !keepTemp) {
      await removeSmokeWorkspace(installDir);
    }
  }
}

async function removeSmokeWorkspace(tempRoot, remove = fsp.rm) {
  await remove(tempRoot, {
    force: true,
    recursive: true,
    // Windows can report ENOTEMPTY briefly while completed binary downloads
    // are still being released by the filesystem. fs.rm retries ENOTEMPTY
    // (and the other documented transient removal errors) with linear
    // backoff; the finite cap still surfaces a persistent cleanup failure.
    maxRetries: CLEANUP_MAX_RETRIES,
    retryDelay: CLEANUP_RETRY_DELAY_MS,
  });
}

function requireArgValue(argv, index, flag) {
  const value = argv[index];
  if (!value || value.startsWith("--")) {
    throw new Error(`${flag} requires a value`);
  }
  return value;
}

function parseCliArgs(argv) {
  const options = {
    mode: "local-smoke",
    packageDir,
    packDir: null,
    tarballPath: null,
    writeTarballPath: null,
  };
  let explicitMode = null;
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (arg === "--pack-and-verify") {
      if (explicitMode && explicitMode !== "pack-and-verify") {
        throw new Error("--pack-and-verify cannot be combined with --verify-tarball");
      }
      explicitMode = "pack-and-verify";
      options.mode = "pack-and-verify";
    } else if (arg === "--verify-tarball") {
      if (explicitMode && explicitMode !== "verify-tarball") {
        throw new Error("--verify-tarball cannot be combined with --pack-and-verify");
      }
      explicitMode = "verify-tarball";
      options.mode = "verify-tarball";
      options.tarballPath = path.resolve(requireArgValue(argv, ++index, arg));
    } else if (arg === "--package-dir") {
      options.packageDir = path.resolve(requireArgValue(argv, ++index, arg));
    } else if (arg === "--pack-dir") {
      options.packDir = path.resolve(requireArgValue(argv, ++index, arg));
    } else if (arg === "--write-tarball-path") {
      options.writeTarballPath = path.resolve(requireArgValue(argv, ++index, arg));
    } else {
      throw new Error(`Unknown argument: ${arg}`);
    }
  }
  return options;
}

async function sha256File(filePath) {
  const content = await fsp.readFile(filePath);
  return crypto.createHash("sha256").update(content).digest("hex");
}

async function runPackAndVerify(cli) {
  const ownsPackDir = !cli.packDir && !cli.writeTarballPath;
  const targetPackDir =
    cli.packDir || (await fsp.mkdtemp(path.join(os.tmpdir(), "codewhale-npm-pack-")));
  try {
    const tarball = await packPackage(cli.packageDir, targetPackDir);
    const receipt = await verifyPackedTarball(tarball);
    const digest = await sha256File(tarball);
    if (cli.writeTarballPath) {
      await fsp.mkdir(path.dirname(cli.writeTarballPath), { recursive: true });
      await fsp.writeFile(cli.writeTarballPath, `${tarball}\n`, "utf8");
    }
    console.log(
      `Verified exact npm tarball ${path.basename(tarball)} (sha256=${digest}) bins=[${receipt.binCommands.join(", ")}]`,
    );
    for (const [command, version] of Object.entries(receipt.versions)) {
      console.log(`  ${command} --version => ${version}`);
    }
  } finally {
    if (ownsPackDir) {
      await removeSmokeWorkspace(targetPackDir);
    }
  }
}

async function runVerifyTarball(cli) {
  if (!cli.tarballPath) {
    throw new Error("--verify-tarball requires a tarball path");
  }
  const receipt = await verifyPackedTarball(cli.tarballPath);
  const digest = await sha256File(cli.tarballPath);
  console.log(
    `Verified exact npm tarball ${path.basename(cli.tarballPath)} (sha256=${digest}) bins=[${receipt.binCommands.join(", ")}]`,
  );
  for (const [command, version] of Object.entries(receipt.versions)) {
    console.log(`  ${command} --version => ${version}`);
  }
}

async function main() {
  const cli = parseCliArgs(process.argv.slice(2));
  if (cli.mode === "pack-and-verify") {
    try {
      await runPackAndVerify(cli);
    } catch (error) {
      console.error(`npm payload verification failed: ${error.message}`);
      process.exitCode = 1;
    }
    return;
  }
  if (cli.mode === "verify-tarball") {
    try {
      await runVerifyTarball(cli);
    } catch (error) {
      console.error(`npm payload verification failed: ${error.message}`);
      process.exitCode = 1;
    }
    return;
  }

  const tempRoot = await fsp.mkdtemp(path.join(os.tmpdir(), "codewhale-npm-smoke-"));
  const suppliedAssetsDir = String(
    process.env.CODEWHALE_SMOKE_ASSETS_DIR || "",
  ).trim();
  const releaseAssetsDir = suppliedAssetsDir
    ? path.resolve(suppliedAssetsDir)
    : path.join(tempRoot, "release-assets");
  const packDir = path.join(tempRoot, "pack");
  const installDir = path.join(tempRoot, "install");
  let keepTemp =
    process.env.CODEWHALE_KEEP_SMOKE_DIR === "1" ||
    process.env.DEEPSEEK_TUI_KEEP_SMOKE_DIR === "1";
  let server;

  try {
    await fsp.mkdir(packDir, { recursive: true });
    await fsp.mkdir(installDir, { recursive: true });

    if (suppliedAssetsDir) {
      const assetDirectoryStat = await fsp.stat(releaseAssetsDir);
      if (!assetDirectoryStat.isDirectory()) {
        throw new Error(`CODEWHALE_SMOKE_ASSETS_DIR is not a directory: ${releaseAssetsDir}`);
      }
      console.log(`Using preassembled release assets from ${releaseAssetsDir}`);
    } else {
      const prepareArgs = [prepareAssetsScript, releaseAssetsDir];
      const cargoTargetDir = String(process.env.CARGO_TARGET_DIR || "").trim();
      if (cargoTargetDir) {
        prepareArgs.push(
          path.join(path.resolve(repoRoot, cargoTargetDir), "release"),
        );
      }
      await runCommand(process.execPath, prepareArgs);
    }
    const served = await serveDirectory(releaseAssetsDir, tempRoot);
    server = served.server;

    const env = {
      CODEWHALE_FORCE_DOWNLOAD: "1",
      CODEWHALE_RELEASE_BASE_URL: served.baseUrl,
      NODE_EXTRA_CA_CERTS: served.caPath,
    };
    const tarball = await packPackage(cli.packageDir, packDir, env);

    await verifyPackedTarball(tarball, {
      env,
      installDir,
      keepTemp: true,
      afterInstall: async (installedDir) => {
        await runCommand("npx", ["--no-install", "codewhale", "doctor", "--help"], {
          cwd: installedDir,
          env,
        });
      },
    });

    console.log(`npm wrapper smoke passed with local assets from ${served.baseUrl}`);
  } catch (error) {
    keepTemp = true;
    console.error(`npm wrapper smoke failed: ${error.message}`);
    console.error(`Smoke workspace retained at ${tempRoot}`);
    process.exitCode = 1;
  } finally {
    if (server) {
      await new Promise((resolve) => server.close(resolve));
    }
    if (!keepTemp) {
      await removeSmokeWorkspace(tempRoot);
    }
  }
}

if (require.main === module) {
  main();
}

module.exports = {
  CLEANUP_MAX_RETRIES,
  CLEANUP_RETRY_DELAY_MS,
  installedBinCommand,
  installedBinTargetPath,
  normalizeBinMap,
  packPackage,
  parsePackJson,
  parsePaxPath,
  readTarballEntries,
  removeSmokeWorkspace,
  resolveWindowsNpmCli,
  serveDirectory,
  verifyPackedTarball,
  verifyTarballArchive,
};
