import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { catalogSets, renderCatalog } from "../scripts/generate-catalog.mjs";
import { MODEL_IDS, PROVIDER_IDS } from "../src/catalog.generated";
import { validateBatch } from "../src/schema";
import { closedModel, closedProvider } from "../src/tally";

const ASSETS = new URL("../../crates/config/assets/", import.meta.url);
const asset = (name: string) => JSON.parse(readFileSync(new URL(name, ASSETS), "utf8"));
const golden = () => JSON.parse(readFileSync(new URL("./golden/local-aggregates-v7.json", import.meta.url), "utf8"));
const withModel = (provider: string, model: string) => {
  const batch = golden();
  batch.events = [{ ...batch.events[4], provider, model }];
  return batch;
};

describe("the generated provider and model sets", () => {
  it("match the Engine's committed catalog assets", () => {
    const committed = readFileSync(new URL("../src/catalog.generated.ts", import.meta.url), "utf8");
    expect(committed, "src/catalog.generated.ts is stale; run npm run generate:catalog").toBe(renderCatalog(catalogSets()));
  });

  it("are sorted, lowercased and free of duplicates", () => {
    const { providers, models } = catalogSets();
    for (const list of [providers, models]) {
      expect(list).toEqual([...list].sort());
      expect(new Set(list).size).toBe(list.length);
      for (const id of list) expect(id).toBe(id.toLowerCase());
    }
    expect([...PROVIDER_IDS]).toEqual(providers);
    expect([...MODEL_IDS]).toEqual(models);
  });

  it("hold every built-in provider id from the descriptor asset and nothing hand-listed", () => {
    const ids: string[] = asset("provider_descriptors.json").providers.map((row: { id: string }) => row.id);
    expect(ids).toHaveLength(52);
    expect([...PROVIDER_IDS].sort()).toEqual(ids.map((id) => id.toLowerCase()).sort());
    for (const id of [
      "deepseek-anthropic", "minimax-anthropic", "modelstudio-token-plan", "modelstudio-token-plan-anthropic",
      "modelstudio-coding-plan", "modelstudio-coding-plan-anthropic", "antigravity", "custom", "siliconflow-cn",
    ]) {
      expect(PROVIDER_IDS.has(id), id).toBe(true);
    }
    expect(PROVIDER_IDS.has("other")).toBe(false);
  });

  it("accepts every built-in provider id as the client spells it and stores it lowercased", () => {
    const ids: string[] = asset("provider_descriptors.json").providers.map((row: { id: string }) => row.id);
    for (const id of ids) {
      const result = validateBatch(withModel(id, "other"));
      expect(result.ok ? "accepted" : result.reason, id).toBe("accepted");
      expect(closedProvider(id)).toBe(id.toLowerCase());
    }
    expect(ids.filter((id) => id !== id.toLowerCase())).toEqual(["siliconflow-CN"]);
    expect(Math.max(...ids.map((id) => id.length))).toBe(33);
  });

  it("accepts every built-in provider id in the schemas current clients send", () => {
    const v4 = JSON.parse(readFileSync(new URL("../../crates/telemetry/tests/golden/v4.json", import.meta.url), "utf8"));
    const ids = (asset("provider_descriptors.json").providers as { id: string }[]).map((provider) => provider.id);
    expect(ids).toContain("siliconflow-CN");
    expect(ids).toContain("modelstudio-coding-plan-anthropic");
    const sorted = [...ids].sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
    const template = v4.events.find((event: { event: string }) => event.event === "model_usage");
    const ending = v4.events.find((event: { event: string }) => event.event === "session_end");
    expect(template && ending).toBeTruthy();
    for (let start = 0; start < sorted.length; start += 32) {
      const batch = { ...v4, events: [{ ...ending, providers: sorted.slice(start, start + 32) }] };
      expect(validateBatch(batch), sorted.slice(start, start + 32).join(",")).toMatchObject({ ok: true });
    }
    for (const id of ids) {
      expect(validateBatch({ ...v4, events: [{ ...template, provider: id }] }), id).toMatchObject({ ok: true });
    }
    expect(validateBatch({ ...v4, events: [{ ...template, provider: "my provider" }] }).ok).toBe(false);
    expect(validateBatch({ ...v4, events: [{ ...template, provider: "x".repeat(41) }] }).ok).toBe(false);
  });

  it("hold the model ids the client may report: catalog models, provider models and reviewed intrinsic ids", () => {
    const catalog = asset("models_dev.bundled.json");
    const corrections = asset("catalog_corrections.json");
    const expected = new Set<string>();
    for (const id of Object.keys(catalog.models)) expected.add(id.toLowerCase());
    for (const provider of Object.values(catalog.providers) as Array<{ models?: Record<string, unknown> }>) {
      for (const id of Object.keys(provider.models ?? {})) expected.add(id.toLowerCase());
    }
    for (const id of Object.keys(corrections.reviewed.intrinsic)) {
      if (id === id.toLowerCase()) expected.add(id);
    }
    expect([...MODEL_IDS].sort()).toEqual([...expected].filter((id) => id.length > 0 && id.length <= 128).sort());
    expect(MODEL_IDS.size).toBe(228);
    expect(MODEL_IDS.has("other")).toBe(false);
  });

  it("accepts every catalogued model id and stores it unchanged", () => {
    for (const id of MODEL_IDS) {
      const result = validateBatch(withModel("anthropic", id));
      expect(result.ok ? "accepted" : result.reason, id).toBe("accepted");
      expect(closedModel(id)).toBe(id);
    }
  });
});
