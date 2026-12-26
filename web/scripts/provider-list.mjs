import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { REGISTRY_SCHEMA, canonicalize, deriveBundledRegistryTrust, validateRegistrySource } from "./facts-publish.mjs";

const ROOT = fileURLToPath(new URL("../../", import.meta.url));
const FILE = "crates/config/assets/provider_descriptors.json";
const sha256 = (text) => `sha256:${createHash("sha256").update(text).digest("hex")}`;
const slug = (value) => typeof value === "string" && /^[a-z0-9][a-z0-9._-]{0,63}$/i.test(value);

function publicProviders({ schema_version: version, providers, descriptors }) {
  if (version !== 3 || !Array.isArray(providers) || !Array.isArray(descriptors)) {
    throw new Error("Expected Engine provider descriptors v3");
  }
  const ids = new Set();
  const owners = new Map();
  function project(rows, origin) {
    return rows.filter((row) => !row.retired && !row.internal_only && row.id !== "custom" &&
      (origin === "descriptor" || row.web)).map((row) => {
      const { id, aliases = [] } = row;
      const label = row.label;
      if (!slug(id) || ids.has(id.toLowerCase())) throw new Error("Invalid or duplicate provider id");
      ids.add(id.toLowerCase());
      if (typeof label !== "string" || !label.trim() || label.length > 200 || /[\p{Cc}\p{Cf}]/u.test(label) ||
          !Array.isArray(aliases) || !aliases.every(slug)) throw new Error(`Invalid public metadata for ${id}`);
      for (const alias of aliases) {
        const name = alias.toLowerCase();
        owners.set(name, !owners.has(name) || owners.get(name) === id ? id : null);
      }
      return { id, label, origin, aliases };
    }).sort((a, b) => a.id < b.id ? -1 : a.id > b.id ? 1 : 0);
  }
  const builtins = project(providers, "builtin");
  const templates = project(descriptors, "descriptor");
  if (!builtins.length || !templates.length) throw new Error("Missing public providers or templates");
  for (const row of [...builtins, ...templates]) {
    const seen = new Set();
    row.aliases = row.aliases.filter((alias) => {
      const name = alias.toLowerCase();
      if (ids.has(name) || owners.get(name) !== row.id || seen.has(name)) return false;
      seen.add(name);
      return true;
    });
  }
  return { builtins, templates };
}

function registryContentHash(content, templates) {
  const trust = deriveBundledRegistryTrust({ descriptors: templates }).providers;
  const providers = content.providers.map((row) => row.origin === "descriptor" ? { ...row, ...trust[row.id] } : row);
  return sha256(JSON.stringify(JSON.parse(canonicalize({ ...content, providers })), null, 2) + "\n");
}

export function buildProviderList({ ref, revision, generatedAt }) {
  if (!ref || !Number.isSafeInteger(revision) || revision <= 0 ||
      !/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$/.test(generatedAt) ||
      Date.parse(generatedAt) !== revision * 1000 ||
      new Date(revision * 1000).toISOString().replace(".000Z", "Z") !== generatedAt) {
    throw new Error("Use --ref <commit> --revision <Unix seconds> --generated-at <matching UTC timestamp> [--out <file>]");
  }
  const git = (...args) => execFileSync("git", args, { cwd: ROOT, encoding: "utf8" });
  const commit = git("rev-parse", "--verify", "--end-of-options", `${ref}^{commit}`).trim();
  const input = git("cat-file", "blob", `${commit}:${FILE}`);
  const { builtins, templates } = publicProviders(JSON.parse(input));
  const content = { providers: [...builtins, ...templates], models: [], offerings: [], dialects: {}, engine_compat: {} };
  const registry = {
    schema: REGISTRY_SCHEMA, revision, generated_at: generatedAt,
    content_hash: registryContentHash(content, templates),
    source: { engine: { repository: "codewhale", commit, files: { [FILE]: sha256(input) } } },
    counts: {
      providers: content.providers.length, providers_builtin: builtins.length, providers_descriptor: templates.length,
      providers_with_naming: 0, models: 0, offerings: 0, offerings_catalog: 0, offerings_transport: 0,
      offerings_selection: 0, corrections: 0, dialect_profiles: 0, dialect_bindings: 0,
    },
    ...content,
  };
  const errors = validateRegistrySource(registry);
  if (errors.length) throw new Error(errors.join("\n"));
  return registry;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    const { values } = parseArgs({ options: {
      ref: { type: "string" }, revision: { type: "string" }, "generated-at": { type: "string" }, out: { type: "string" },
    } });
    const list = buildProviderList({ ref: values.ref, revision: Number(values.revision), generatedAt: values["generated-at"] });
    const json = JSON.stringify(list, null, 2) + "\n";
    if (values.out) writeFileSync(values.out, json, { flag: "wx" });
    else process.stdout.write(json);
  } catch (error) {
    console.error(`provider-list: ${error.message}`);
    process.exitCode = 1;
  }
}
