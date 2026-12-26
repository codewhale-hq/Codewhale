#!/usr/bin/env node
import { readFileSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { isDeepStrictEqual, parseArgs } from "node:util";
import {
  LARGE_CHANGE_MS, MODEL_LIST_PATH, MODEL_LIST_UPSTREAM, REFRESH_EVERY_MS, UPDATED_HEADER, addEarlyModels,
  countModelList, dropProblem, earlyKey, earlyModelProblems, readModelList, shippedProviderNames, sizeProblem,
} from "../lib/model-list-rules.mjs";

const FILE = fileURLToPath(new URL("../data/early-models.json", import.meta.url));
const DESCRIPTORS = fileURLToPath(new URL("../../crates/config/assets/provider_descriptors.json", import.meta.url));
const HOUR_MS = 60 * 60 * 1000;
const STALE_MS = REFRESH_EVERY_MS + HOUR_MS;
const NEXT = "Review web/data/early-models.json before landing it. Once the website job is enabled it checks main every 15 minutes.";
const COPIED = [
  "family", "attachment", "reasoning", "reasoning_options", "interleaved", "tool_call", "structured_output",
  "temperature", "open_weights", "modalities", "limit",
];
const USAGE = `Get a new model onto the codewhale.net list sooner than the 4-hour refresh.

  npm run early-model -- add <provider>/<model> --like <model> --source <https link> [options]
      Works whether or not Models.dev has the model yet. If it does, this asks the
      website to fetch it now, and Models.dev's own details are used.
  npm run early-model -- remove <provider>/<model>
  npm run early-model -- check [<provider>/<model>]
      Says what is live on codewhale.net and warns when the list has stopped updating.
  npm run early-model -- refresh-now
  npm run early-model -- accept-large-change
      Shows what Models.dev dropped, then lets the website accept one large change.

Options for add. Anything left out is copied from the --like model, except the price.
  --name "Claude Opus 5"      name shown in the app (default: the model id)
  --context 1000000           context window in tokens
  --output 128000             largest answer in tokens
  --price 5/25[/0.5[/6.25]]   USD per million tokens: input/output/cache read/cache write
  --same-price                copy the --like model's price
  --released 2026-12-22       release date (default: today)

${NEXT}`;

const today = (now) => new Date(now).toISOString().slice(0, 10);

function splitId(value) {
  const slash = value?.indexOf("/") ?? -1;
  if (slash < 1 || slash === value.length - 1) throw new Error("give the model as <provider>/<model>");
  return [value.slice(0, slash), value.slice(slash + 1)];
}

export function resolveProvider(name, list, shipped) {
  const appId = shipped.get(name.toLowerCase());
  if (!appId) throw new Error(`${name} is not a provider the app ships. New providers require separate approval.`);
  const ids = Object.keys(list.providers);
  const exact = ids.find((id) => id.toLowerCase() === name.toLowerCase());
  const matches = exact ? [exact] : ids.filter((id) => shipped.get(id.toLowerCase()) === appId);
  if (matches.length === 1) return matches[0];
  throw new Error(matches.length ? `${name} has several lists on Models.dev; pick one of ${matches.join(", ")}`
    : `Models.dev has no list for ${name}, so a model cannot be added there by hand`);
}

const rowOf = (list, provider, id) => {
  const rows = list.providers[provider]?.models ?? {};
  return Object.hasOwn(rows, id) ? rows[id] : undefined;
};

function whole(value, option) {
  if (!/^[1-9]\d*$/.test(value)) throw new Error(`--${option} needs a whole number of tokens`);
  return Number(value);
}

export function earlyModelFrom(list, shipped, target, options, now) {
  const [name, id] = splitId(target);
  const provider = resolveProvider(name, list, shipped);
  const rows = list.providers[provider].models;
  if (!options.like) throw new Error("--like <model> is needed: name the closest model on the same provider");
  const like = rows[options.like.startsWith(`${name}/`) && !rows[options.like] ? options.like.slice(name.length + 1) : options.like];
  if (!like) throw new Error(`${provider} has no model ${options.like} on Models.dev`);
  if (like.provider?.npm) {
    throw new Error(`${provider} picks a connection type for each model, which cannot be set by hand. Wait for Models.dev.`);
  }
  if (options.price && options["same-price"]) throw new Error("use --price or --same-price, not both");
  const row = { id, name: options.name ?? id, release_date: options.released ?? today(now), last_updated: today(now) };
  for (const field of COPIED) if (like[field] !== undefined) row[field] = structuredClone(like[field]);
  if (options.context) { row.limit = { ...row.limit, context: whole(options.context, "context") }; delete row.limit.input; }
  if (options.output) row.limit = { ...row.limit, output: whole(options.output, "output") };
  if (options.price) {
    const rates = options.price.split("/").map((rate) => (/^\d+(?:\.\d+)?$/.test(rate) ? Number(rate) : NaN));
    if (rates.length < 2 || rates.length > 4 || rates.some(Number.isNaN)) throw new Error("--price needs input/output, such as 5/25");
    row.cost = Object.fromEntries(rates.map((rate, index) => [["input", "output", "cache_read", "cache_write"][index], rate]));
  } else if (options["same-price"]) {
    if (!like.cost) throw new Error(`${like.id} has no price to copy`);
    row.cost = structuredClone(like.cost);
  }
  return { provider, added: today(now), source: options.source ?? "", row };
}

async function fetchList(url, owner) {
  const response = await fetch(url, {
    headers: { "User-Agent": "codewhale-web-models" }, signal: AbortSignal.timeout(60_000),
  });
  if (!response.ok) throw new Error(`${owner} answered HTTP ${response.status}`);
  return { ...readModelList(await response.json()), updated: response.headers.get(UPDATED_HEADER) };
}

const fetchLive = () => fetchList(`https://codewhale.net${MODEL_LIST_PATH}`, "codewhale.net");

async function loadUpstream(path, shipped) {
  const { list, dropped } = path ? readModelList(JSON.parse(readFileSync(path, "utf8")))
    : await fetchList(MODEL_LIST_UPSTREAM, "Models.dev");
  const counts = countModelList(list, shipped);
  const tooSmall = sizeProblem(counts);
  if (tooSmall) throw new Error(`Models.dev looks wrong right now: ${tooSmall}`);
  return { list, dropped, counts };
}

const some = (names, most = 10) => names.slice(0, most).join(", ") + (names.length > most ? ` and ${names.length - most} more` : "");

export function lostModels(before, after, shipped) {
  const providers = Object.keys(before.providers).filter((id) => !after.providers[id]);
  const lines = providers.length ? [`Providers that go: ${some(providers, 50)}`] : [];
  let other = 0;
  for (const [id, provider] of Object.entries(before.providers)) {
    const gone = Object.keys(provider.models).filter((row) => !after.providers[id]?.models[row]);
    if (gone.length && shipped.has(id.toLowerCase())) lines.push(`${id} loses ${gone.length} of ${Object.keys(provider.models).length}: ${some(gone)}`);
    else other += gone.length;
  }
  if (other) lines.push(`Models that go from providers the app does not ship: ${other}`);
  const base = Object.keys(before.models).filter((id) => !after.models[id]);
  if (base.length) lines.push(`Base models that go: ${base.length}: ${some(base)}`);
  return lines;
}

function liveReport({ live, upstream, file, target, shipped, now }) {
  const lines = [];
  const age = now - Date.parse(live.updated ?? "");
  lines.push(`codewhale.net: last refreshed ${live.updated ?? "at an unknown time"}${Number.isFinite(age) ? `, ${(age / HOUR_MS).toFixed(1)} hours ago` : ""}.`);
  if (!(age <= STALE_MS)) {
    lines.push("WARNING: the list has stopped updating. It should refresh every 4 hours.",
      "The [model-list] line in the codewhale-web Worker logs gives the reason. See docs/CATALOG_REFRESH.md.");
  }
  const refused = upstream && dropProblem(upstream.counts, countModelList(live.list, shipped));
  if (refused) lines.push(`WARNING: the website refuses the current Models.dev list: ${refused}. If that is real, run accept-large-change.`);
  if (file.refresh_requested && !(Date.parse(live.updated ?? "") >= Date.parse(file.refresh_requested))) {
    lines.push(`The refresh asked for at ${file.refresh_requested} is not live yet.`);
  }

  const asked = file.models.map((entry) => [entry.provider, entry.row.id, entry.row]);
  if (target) {
    const [name, id] = splitId(target);
    const provider = resolveProvider(name, live.list, shipped);
    if (!asked.some(([other, row]) => other === provider && row === id)) asked.push([provider, id, null]);
  }
  for (const [provider, id, ours] of asked) {
    const row = rowOf(live.list, provider, id);
    const theirs = upstream && rowOf(upstream.list, provider, id);
    const wanted = theirs ?? ours;
    const same = !wanted || (row && isDeepStrictEqual({ ...row, provider: null }, { ...wanted, provider: null }));
    lines.push(`${provider}/${id}: ${!row ? wanted ? "not live yet" : "not on codewhale.net" : same ? "live" : "live, but the latest details are not"}`);
  }
  if (upstream) {
    const kept = new Set(file.models.map(earlyKey));
    const extra = Object.entries(live.list.providers).flatMap(([provider, { models }]) => Object.keys(models)
      .filter((id) => !rowOf(upstream.list, provider, id) && !kept.has(`${provider.toLowerCase()}/${id}`)).map((id) => `${provider}/${id}`));
    if (extra.length) lines.push(`Still on codewhale.net but no longer on Models.dev or in our file: ${some(extra)}`);
  }
  return lines;
}

export async function run(argv, { now = Date.now(), print = console.log } = {}) {
  const { values, positionals: [command, target, ...rest] } = parseArgs({
    args: argv, allowPositionals: true,
    options: {
      like: { type: "string" }, source: { type: "string" }, name: { type: "string" }, context: { type: "string" },
      output: { type: "string" }, price: { type: "string" }, "same-price": { type: "boolean" }, released: { type: "string" },
      file: { type: "string", default: FILE }, catalog: { type: "string" }, help: { type: "boolean", short: "h" },
    },
  });
  if (values.help || rest.length || !["add", "remove", "refresh-now", "check", "accept-large-change"].includes(command)) {
    print(USAGE);
    return values.help ? 0 : 2;
  }

  const file = JSON.parse(readFileSync(values.file, "utf8"));
  const shipped = shippedProviderNames(JSON.parse(readFileSync(DESCRIPTORS, "utf8")));
  let upstream = null;
  try {
    upstream = await loadUpstream(values.catalog, shipped);
  } catch (error) {
    if (command !== "remove" && command !== "check") throw error;
    print(`Not checked against Models.dev: ${error.message}`);
  }
  const changes = [];
  let confirm = "check";

  if (command === "add") {
    const [name, id] = splitId(target);
    const provider = resolveProvider(name, upstream.list, shipped);
    if (rowOf(upstream.list, provider, id)) {
      file.refresh_requested = new Date(now).toISOString();
      changes.push(`Models.dev already lists ${provider}/${id}, so nothing was copied and its own details are used.`,
        "The website will fetch it at its next check instead of waiting for the 4-hour refresh.");
    } else {
      const entry = earlyModelFrom(upstream.list, shipped, target, values, now);
      const index = file.models.findIndex((other) => earlyKey(other) === earlyKey(entry));
      if (index >= 0) file.models[index] = entry;
      else file.models.push(entry);
      changes.push(`${index >= 0 ? "Replaced" : "Added"} ${entry.provider}/${entry.row.id}, copied from ${values.like}:`,
        JSON.stringify(entry.row, null, 2),
        entry.row.cost ? "Check the price above against the source." : "Price: not set, so the app shows it as unknown. Use --price to set it.");
    }
    confirm = `check ${provider}/${id}`;
  } else if (command === "remove") {
    const [name, id] = splitId(target);
    const appId = shipped.get(name.toLowerCase());
    const matches = file.models.filter((entry) => entry.row.id === id &&
      (entry.provider.toLowerCase() === name.toLowerCase() || (appId && shipped.get(entry.provider.toLowerCase()) === appId)));
    if (!matches.length) throw new Error(`${target} is not in early-models.json`);
    const exact = matches.find((entry) => entry.provider.toLowerCase() === name.toLowerCase());
    if (!exact && matches.length > 1) throw new Error(`pick one of ${matches.map((entry) => entry.provider).join(", ")}`);
    const remove = exact ?? matches[0];
    changes.push(`Removed ${remove.provider}/${remove.row.id}`);
    file.models = file.models.filter((entry) => entry !== remove);
    confirm = `check ${target}`;
  } else if (command === "refresh-now") {
    file.refresh_requested = new Date(now).toISOString();
    changes.push("The website will fetch Models.dev at its next check instead of waiting for the 4-hour refresh.");
  } else if (command === "accept-large-change") {
    const live = await fetchLive().catch((error) => {
      throw new Error(`nothing was written: cannot show what would be lost: ${error.message}`);
    });
    const problem = dropProblem(upstream.counts, countModelList(live.list, shipped));
    if (!problem) {
      print("Nothing to accept: the website takes the current Models.dev list as it is. Nothing was written.");
      return 0;
    }
    file.accept_large_change_until = new Date(now + LARGE_CHANGE_MS).toISOString();
    changes.push(`The website refuses the current Models.dev list: ${problem}. Accepting it means:`,
      ...lostModels(live.list, upstream.list, shipped).map((line) => `  ${line}`),
      `It accepts one large change, once, until ${file.accept_large_change_until} (24 hours from now). Do not commit if the losses above look wrong.`);
  }

  const problems = earlyModelProblems(file);
  for (const entry of problems.length ? [] : file.models) {
    if (!shipped.has(entry.provider.toLowerCase())) problems.push(`${entry.provider} is not a provider the app ships`);
  }
  const { applied, listed, unknownProvider } = upstream && !problems.length ? addEarlyModels(structuredClone(upstream.list), file, shipped)
    : { applied: [], listed: [], unknownProvider: [] };
  if (command === "add" && unknownProvider.length) problems.push(`Models.dev has no list for ${unknownProvider.join(", ")}`);
  if (problems.length) throw new Error(`${command === "check" ? "early-models.json cannot be used" : "nothing was written"}:\n  ${problems.join("\n  ")}`);
  if (command !== "check") writeFileSync(values.file, `${JSON.stringify(file, null, 2)}\n`);

  for (const line of changes) print(line);
  if (upstream) {
    const { counts, dropped } = upstream;
    print(`Models.dev: ${counts.providers} providers, ${counts.rows} models${dropped.length ? `, ${dropped.length} unreadable and left out` : ""}.`);
    print(`Added early by us: ${applied.map((pair) => pair.join("/")).join(", ") || "none"}.`);
  }
  if (unknownProvider.length) print(`WARNING: not added, because Models.dev has no list for its provider: ${unknownProvider.join(", ")}`);
  if (listed.length) print(`Models.dev now lists ${listed.join(", ")}, so our copy is ignored. You can remove it.`);
  if (command === "check") {
    if (file.accept_large_change_until && Date.parse(file.accept_large_change_until) <= now) {
      print(`accept_large_change_until (${file.accept_large_change_until}) has passed and does nothing.`);
    }
    const live = await fetchLive().catch((error) => { print(`WARNING: cannot say what is live: ${error.message}`); });
    for (const line of live ? liveReport({ live, upstream, file, target, shipped, now }) : []) print(line);
    return 0;
  }
  print(`Next: ${NEXT}\nThen confirm it is live: npm run early-model -- ${confirm}`);
  return 0;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  run(process.argv.slice(2)).then((code) => { process.exitCode = code; }, (error) => {
    console.error(`early-model: ${error.message}`);
    process.exitCode = 1;
  });
}
