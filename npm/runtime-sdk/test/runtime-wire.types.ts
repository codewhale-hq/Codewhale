import type {
  RuntimeImageInput, RuntimeEventEnvelope, RuntimeCapabilities,
  RuntimeExperimentalCapabilities, DynamicToolSpec, DynamicToolSpecOutput,
  DynamicToolItemStatus, DynamicToolCallParams, DynamicToolCallResult,
  DynamicToolCallContent, TurnEnvironmentParams, FleetTaskWorkerProfile,
  FleetRunCreateSpec, FleetRunDetail,
} from "../index.js";
import { createRuntimeClient } from "../index.js";
import type { Json } from "../generated/runtime.js";

type Assert<T extends true> = T;
type RootUndefinedIsRejected = Assert<undefined extends Json ? false : true>;
type ArrayUndefinedIsRejected = Assert<undefined[] extends Json ? false : true>;
type PublishedSpecRequiresDefault = Assert<{} extends Pick<DynamicToolSpecOutput, "defer_loading"> ? false : true>;

declare const image: RuntimeImageInput;
declare const capabilities: RuntimeCapabilities;
declare const experimental: RuntimeExperimentalCapabilities;
declare const publishedSpec: DynamicToolSpecOutput;
declare const status: DynamicToolItemStatus;
declare const content: DynamicToolCallContent;
declare const environment: TurnEnvironmentParams;

const inputSpec: DynamicToolSpec = { name: "fixture", description: "fixture", input_schema: {} };
const result: DynamicToolCallResult = { success: false };
const request: DynamicToolCallParams = { thread_id: "thread", turn_id: "turn", call_id: "call", tool: "fixture", arguments: {} };
const event: RuntimeEventEnvelope = {
  schema_version: 1, seq: 1, event: "tool_call.requested", kind: "tool_call.requested",
  thread_id: "thread", turn_id: "turn", item_id: null, timestamp: "now", payload: request,
};
const values: Json = [image, capabilities, experimental, inputSpec, publishedSpec, status, content, environment, result, request, event];
const optionalMembers: Json = { optional: undefined, nested: { omitted: undefined, values } };
void optionalMembers;

const settlement: Promise<void> = createRuntimeClient().deliverDynamicToolResult(request, result, { signal: new AbortController().signal });
void settlement;

const worker: FleetTaskWorkerProfile = { agent_profile: "reviewer", expected_revision: "rev-1", provider: "openai", model: "example" };
const provider: string | null | undefined = worker.provider;
const mission: FleetRunCreateSpec = {
  target: "this_computer", coordinator_thread_id: "thread-1",
  roles: [{ name: "reviewer", agent_profile: "reviewer", expected_revision: "rev-1" }],
  workflow: { id: "review", kind: "parallel", tasks: [{ id: "task", name: "Review", instructions: "Review.", worker }] },
};
const legacyMission: FleetRunCreateSpec = {
  target: "this_computer", roles: [{ name: "reviewer" }],
  workflow: { id: "review", kind: "parallel", tasks: [{ id: "task", name: "Review", instructions: "Review." }] },
};
const nullableWorker: FleetTaskWorkerProfile = { provider: null, expected_revision: null };
const nullableMission: FleetRunCreateSpec = { ...legacyMission, coordinator_thread_id: null, roles: [{ name: "reviewer", expected_revision: null }] };
declare const detail: FleetRunDetail;
const returnedProvider: string | null | undefined = detail.task_specs[0].worker?.provider;
const coordinator: string | null | undefined = detail.coordinator_thread_id;
void [provider, mission, legacyMission, nullableWorker, nullableMission, returnedProvider, coordinator];
