const schema = "https://agent-plugins.org/schemas/plugin.json";
const versionPattern = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$/u;
const reserved = /^(?:con|prn|aux|nul|(?:com|lpt)[1-9])(?:\.|$)/iu;

function fields(value, allowed) {
  if (!value || typeof value !== "object" || Array.isArray(value) ||
      ![Object.prototype, null].includes(Object.getPrototypeOf(value)) ||
      !Object.keys(value).every((field) => allowed.includes(field))) {
    throw new TypeError("Expected an object with fields " + allowed.join(", "));
  }
}

function text(value, field) {
  if (typeof value !== "string" || !value.trim() || value.includes("\0")) {
    throw new TypeError(field + " must contain text");
  }
  return value;
}

function name(value, field) {
  if (typeof value !== "string" || value.length > 64 || reserved.test(value) ||
      !/^(?!.*(?:--|\.\.))[a-z0-9](?:[a-z0-9.-]*[a-z0-9])?$/u.test(value)) {
    throw new TypeError("Invalid " + field + " name");
  }
  return value;
}

function version(value) {
  const match = typeof value === "string" && versionPattern.exec(value);
  if (!match || match[4]?.split(".").some((part) => /^0\d+$/u.test(part)) ||
      match.slice(1, 4).some((part) => part.length > 20 || BigInt(part) > 18446744073709551615n)) {
    throw new TypeError("Expected a semantic version");
  }
  return value;
}

function phrases(value, field) {
  if (!Array.isArray(value) || (field === "contains" && !value.length)) {
    throw new TypeError("Expected phrases for " + field);
  }
  return Array.from(value, (item) => text(item, field));
}

function json(value) {
  return JSON.stringify(value, null, 2) + "\n";
}

export function createPluginFiles(options) {
  fields(options, ["name", "version", "description", "license", "native", "skills"]);
  const manifest = {
    $schema: schema,
    name: name(options.name, "plugin"),
    version: version(options.version),
    description: text(options.description, "description"),
  };
  if (options.license !== undefined) manifest.license = text(options.license, "license");
  const files = new Map();
  if (options.native !== undefined) {
    fields(options.native, ["path", "source"]);
    const { path, source } = options.native;
    if (typeof path !== "string" || !/^[a-zA-Z0-9_-]+\.(?:mts|mjs|js)$/u.test(path) ||
        reserved.test(path) || path.length > 255) {
      throw new TypeError("Expected a root .mts, .mjs or .js filename");
    }
    manifest.extensions = { "net.codewhale": { native: { path } } };
    files.set(path, text(source, "native source"));
  }
  const cases = [];
  const skills = options.skills === undefined ? [] : options.skills;
  if (!Array.isArray(skills)) throw new TypeError("Expected a list of skills");
  for (const skill of skills) {
    fields(skill, ["name", "description", "body", "contains", "excludes"]);
    const id = name(skill.name, "skill");
    if (id.includes(".")) throw new TypeError("Use hyphens in skill names");
    const file = "skills/" + id + "/SKILL.md";
    if (files.has(file)) throw new TypeError("Duplicate skill name");
    const description = JSON.stringify(text(skill.description, "skill description"));
    const body = text(skill.body, "skill body");
    files.set(file, [
      "---", "name: " + id, "description: " + description,
      "invocation: explicit-only", "---", "", body.trim(), "",
    ].join("\n"));
    if (skill.contains !== undefined || skill.excludes !== undefined) {
      const test = { skill: id, contains: phrases(skill.contains, "contains") };
      if (skill.excludes !== undefined) test.excludes = phrases(skill.excludes, "excludes");
      cases.push(test);
    }
  }
  if (!files.size) throw new TypeError("Add a skill or a native entry");
  files.set("plugin.json", json(manifest));
  if (cases.length) {
    const suite = json({ version: 1, cases });
    if (cases.length > 1000 || new TextEncoder().encode(suite).length > 1024 * 1024) {
      throw new TypeError("A suite can contain up to 1000 cases in 1 MiB");
    }
    files.set("plugin.eval.json", suite);
  }
  return files;
}
