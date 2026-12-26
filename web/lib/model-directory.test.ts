import { describe, expect, it } from "vitest";
import { buildDirectory, filterDirectory, readDirectory } from "./model-directory";
import { addEarlyModels, earlyModelProblems, readModelList, type ModelList } from "./model-list-rules.mjs";

const checked = "2026-12-26T00:00:00Z";
const shipped = new Map([["deepinfra", "deepinfra"], ["trustedrouter", "trustedrouter"], ["tencent-tokenhub", "tencent"]]);
const labels = new Map([["deepinfra", "DeepInfra"], ["trustedrouter", "TrustedRouter"], ["tencent", "Tencent TokenHub"]]);

function sample(): ModelList {
  return {
    models: { "tencent/hy4.1-flash": { id: "tencent/hy4.1-flash", name: "Hy4.1 flash", release_date: "2026-12-24" } },
    providers: {
      "tencent-tokenhub": { id: "tencent-tokenhub", models: {
        "hy4-flash": { id: "hy4-flash", canonical_model_id: "tencent/hy4.1-flash", limit: { context: 1048576 } },
        "non-chat": { id: "non-chat", modalities: { output: ["audio"] } },
        old: { id: "old", status: "deprecated" },
      } },
      deepinfra: { id: "deepinfra", models: {
        "tencent/Hy4.1-flash": { id: "tencent/Hy4.1-flash", canonical_model_id: "tencent/hy4.1-flash", limit: { output: 65536 } },
      } },
      trustedrouter: { id: "trustedrouter", models: {} },
      unknown: { id: "unknown", models: { unapproved: { id: "unapproved" } } },
    },
  };
}

describe("public model directory", () => {
  it("groups launches for display while keeping each provider's IDs and limits", () => {
    const list = sample();
    const models = [["deepinfra", "inclusionAI/Ling-3.3-flash"], ["trustedrouter", "inclusionai/ling-3.3-flash"]]
      .map(([provider, id]) => ({
        provider, added: "2026-12-26", source: "https://example.org/models",
        row: { id, name: "Ant Ling 3.3 Flash", release_date: "2026-12-25",
          modalities: { input: ["text"], output: ["text"] }, limit: { context: 262144 } },
      }));
    const file = { models, refresh_requested: null, accept_large_change_until: null };
    expect(earlyModelProblems(file)).toEqual([]);
    addEarlyModels(list, file, shipped);
    const out = buildDirectory(list, checked, shipped, labels);
    expect(readDirectory(JSON.parse(JSON.stringify(out)))).toEqual(out);
    expect(out.models.map((m) => m.name)).toEqual(["Ant Ling 3.3 Flash", "Hy4.1 flash"]);
    expect(filterDirectory(out, "antling 3.3", "trustedrouter")[0].routes).toEqual([
      { id: "inclusionai/ling-3.3-flash", provider: "trustedrouter", context: 262144, output: null },
    ]);
    expect(filterDirectory(out, "Tencent TokenHub HY 4.1 Flash", "")[0].routes).toEqual([
      { id: "hy4-flash", provider: "tencent-tokenhub", context: 1048576, output: null },
    ]);
    expect(filterDirectory(out, "deepinfra", "trustedrouter")).toEqual([]);
    expect(filterDirectory(out, "tencent/Hy4.1-flash", "deepinfra")[0].routes[0].output).toBe(65536);
  });

  it("searches a provider's current name even when the upstream base model has its previous name", () => {
    const list = sample();
    list.models["tencent/hy4.1-flash"].name = "Previous name";
    list.providers["tencent-tokenhub"].models["hy4-flash"].name = "Newest flash";
    const result = filterDirectory(buildDirectory(list, checked, shipped, labels), "newest", "tencent-tokenhub");
    expect(result[0]).toMatchObject({ name: "Newest flash", routes: [{ id: "hy4-flash" }] });
  });

  it("groups identical namespaced IDs for display only when their shared model is unambiguous", () => {
    const list = sample();
    const id = "lab/model-1.0";
    list.providers.deepinfra.models[id] = { id, canonical_model_id: "lab/model-1-0" };
    list.providers.trustedrouter.models[id] = { id, limit: { context: 64000 } };
    const directory = () => buildDirectory(list, checked, shipped, labels);
    const shared = directory().models.find((model) => model.key === "lab/model-1-0");
    expect(shared?.routes.map((row) => [row.id, row.context])).toEqual([[id, null], [id, 64000]]);
    expect(list.providers.trustedrouter.models[id]).not.toHaveProperty("canonical_model_id");
    list.providers["tencent-tokenhub"].models[id] = { id, canonical_model_id: "lab/other" };
    expect(directory().models.find((model) => model.key === id)?.routes).toEqual([
      { id, provider: "trustedrouter", context: 64000, output: null },
    ]);
  });

  it("rejects missing, damaged or ambiguous cached pages", () => {
    const out = buildDirectory(sample(), checked, shipped, labels);
    for (const invalid of [null, {}, { ...out, updated: "invalid" }, { ...out, models: [] }, { ...out, providers: [] },
      { ...out, models: [...out.models, ...out.models] }, { ...out, providers: [{ id: "tencent-tokenhub", label: "bad\u202e" }] }]) {
      expect(readDirectory(invalid)).toBeNull();
    }
  });

  it("does not let malformed provider keys or nested transport settings through", () => {
    const list = sample();
    list.providers.impostor = { id: "deepinfra", models: {} };
    const row = list.providers["tencent-tokenhub"].models["hy4-flash"];
    Object.assign(row, {
      reasoning_options: [{ type: "toggle", body: { default: true } }],
      interleaved: { field: "reasoning_content", headers: {} },
      cost: { tiers: [{ tier: { size: 10, api: "x" }, headers: {}, input: 3 }] },
    });
    const result = readModelList(list);
    expect(result.list.providers.impostor).toBeUndefined();
    expect(row.reasoning_options).toEqual([{ type: "toggle" }]);
    expect(row.interleaved).toEqual({ field: "reasoning_content" });
    expect(row.cost).toEqual({ tiers: [{ tier: { size: 10 }, input: 3 }] });
  });
});
