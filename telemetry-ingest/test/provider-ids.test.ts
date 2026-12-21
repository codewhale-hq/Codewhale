import { readFileSync } from "node:fs";
import { afterEach, describe, expect, it, vi } from "vitest";

import { BLOB_COLUMNS } from "../src/datapoint";
import worker from "../src/index";
import { type Batch, validateBatch } from "../src/schema";
import { harness, postJson } from "./support";

const exceptions = ["siliconflow-CN", "modelstudio-coding-plan-anthropic"];
const descriptors = new URL("../../crates/config/assets/provider_descriptors.json", import.meta.url);
const ids: string[] = JSON.parse(readFileSync(descriptors, "utf8")).providers.map(
  ({ id }: { id: string }) => id,
);

function golden(version: number): Batch {
  const path = new URL(`../../crates/telemetry/tests/golden/v${version}.json`, import.meta.url);
  return JSON.parse(readFileSync(path, "utf8"));
}

afterEach(() => vi.unstubAllGlobals());

describe.each([4, 6])("schema %i provider IDs", (version) => {
  it("accepts every Engine descriptor in both fields", () => {
    expect(ids).toEqual(expect.arrayContaining(exceptions));
    const batch = golden(version);
    const end = batch.events.find((row) => row.event === "session_end")!;
    const model = batch.events.find((row) => row.event === "model_usage")!;
    for (const id of ids) {
      end.providers = [id];
      model.provider = id;
      expect(validateBatch(batch), id).toMatchObject({ ok: true });
    }
  });

  it.each(exceptions)("writes the complete batch with %s and makes no processor request", async (id) => {
    const sink = vi.fn();
    vi.stubGlobal("fetch", sink);
    const batch = golden(version);
    const providers = ["custom", id].sort();
    batch.events.find((row) => row.event === "session_end")!.providers = providers;
    batch.events.find((row) => row.event === "model_usage")!.provider = id;
    const { env, written } = harness();
    const response = await worker.fetch(postJson(batch), {
      ...env,
      POSTHOG_HOST: "https://us.i.posthog.com",
      POSTHOG_PROJECT_TOKEN: "phc_local_test_fixture",
      POSTHOG_IP_SAFE_EGRESS_VERIFIED: "true",
    });
    expect(response.status).toBe(204);
    expect(written.map((row) => row.blobs[0])).toEqual(batch.events.map((row) => row.event));
    const column = BLOB_COLUMNS.indexOf("providers");
    expect(written.find((row) => row.blobs[0] === "session_end")!.blobs[column]).toBe(providers.join(","));
    expect(written.find((row) => row.blobs[0] === "model_usage")!.blobs[column]).toBe(id);
    expect(sink).not.toHaveBeenCalled();
  });

  it("continues to reject other mixed-case or long IDs in either field", () => {
    for (const id of ["siliconflow-Cn", "Private", "a".repeat(33), "modelstudio-coding-plan-anthropix"]) {
      const batch = golden(version);
      batch.events.find((row) => row.event === "session_end")!.providers = [id];
      expect(validateBatch(batch).ok, id).toBe(false);
      const other = golden(version);
      other.events.find((row) => row.event === "model_usage")!.provider = id;
      expect(validateBatch(other).ok, id).toBe(false);
    }
  });

  it("keeps the sorting and deduplication rules for the two IDs", () => {
    const batch = golden(version);
    const end = batch.events.find((row) => row.event === "session_end")!;
    for (const providers of [exceptions, [exceptions[0], exceptions[0]]]) {
      end.providers = providers;
      expect(validateBatch(batch)).toMatchObject({ ok: false, reason: expect.stringContaining("sorted") });
    }
  });
});

it.each([1, 2, 3])("preserves the original schema %i provider rule", (version) => {
  const batch = golden(version);
  expect(validateBatch(batch).ok).toBe(true);
  for (const id of exceptions) {
    batch.events.find((row) => row.event === "session_end")!.providers = [id];
    expect(validateBatch(batch)).toMatchObject({ ok: false, reason: expect.stringContaining("providers") });
  }
});
