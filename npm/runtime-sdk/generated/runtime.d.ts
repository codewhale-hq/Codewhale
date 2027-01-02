
export type Json = null | boolean | number | string | Json[] | { [key: string]: Json | undefined }

export type ApprovalKind = 'third_party_search' | 'account_connector'

export type DynamicToolCallContent = { type: 'input_text'; text: string } | { type: 'input_image'; image_url: string }

export type DynamicToolCallParams = {
  thread_id: string
  turn_id: string
  call_id: string
  namespace?: string
  tool: string
  arguments: Json
  [key: string]: Json | undefined
}

export type DynamicToolCallResult = {
  success: boolean
  content?: DynamicToolCallContent[]
  [key: string]: Json | undefined
}

export type DynamicToolItemStatus = 'in_progress' | 'completed' | 'failed'

export type DynamicToolSpec = {
  namespace?: (string | null)
  name: string
  description: string
  input_schema: Json
  defer_loading?: boolean
  [key: string]: Json | undefined
}

export type DynamicToolSpecOutput = {
  namespace?: string
  name: string
  description: string
  input_schema: Json
  defer_loading: boolean
  [key: string]: Json | undefined
}

export type FleetProfileDocument = {
  id: string
  kind: FleetProfileDocumentKind
  origin: string
  path: (string | null)
  text: string
  revision: string
  writable: boolean
  refusal_reason: (string | null)
}

export type FleetProfileDocumentKind = 'profile' | 'fleet'

export type RuntimeCapabilities = {
  client_token_intents: boolean
  account_session: boolean
  thread_remote_control: boolean
  computer_remote_control: boolean
  account_model_owner: boolean
  session_provider_keys: boolean
  threads: boolean
  thread_graph: boolean
  thread_child_outcomes: boolean
  thread_child_outcome_close: boolean
  thread_turn_expected_revision: boolean
  thread_pull_request_refs: boolean
  thread_create_idempotency: boolean
  exact_route_thread_create: boolean
  thread_idle_precondition: boolean
  thread_patch_undo_turn_id: boolean
  thread_model_hotswitch: boolean
  thread_scoped_reads: boolean
  thread_scoped_git_writes: boolean
  thread_scoped_file_writes: boolean
  thread_scoped_snapshots: boolean
  thread_scoped_terminals: boolean
  worktrees: boolean
  job_operations: boolean
  thread_shell_consent: boolean
  thread_standing_context: boolean
  workspace_customizations: boolean
  turns: boolean
  turn_operation_idempotency: boolean
  turn_operation_lookup: boolean
  watch_event_turns: boolean
  structured_review_turns: boolean
  structured_review_version: number
  automation_mutation_preconditions: boolean
  turn_image_inputs: boolean
  turn_output_token_limit: boolean
  profile_constitution: boolean
  turn_steer: boolean
  turn_interrupt: boolean
  event_replay: boolean
  external_tools: boolean
  environments: boolean
  worker_runtime: boolean
  fleet_run_create: boolean
  fleet_worker_provider_pins: boolean
  fleet_mission_board: boolean
  fleet_worker_model_pool: boolean
  fleet_selected_models: boolean
  thread_fleet_members: boolean
  thread_fleet_member_durable_operations_v1: boolean
  fleet_run_start: boolean
  fleet_event_replay: boolean
  fleet_event_stream: boolean
  fleet_local_target: boolean
  fleet_worker_thread_executor: boolean
  thread_goals: boolean
  session_roles: boolean
  memory: boolean
  mcp_server_management: boolean
  skill_lifecycle: boolean
  skill_detail: boolean
  plugin_management: boolean
  agent_mail: boolean
  event_stream_resume: boolean
  permission_rules: boolean
  approval_remember_workspace: boolean
  approval_grants_list: boolean
  search_consent: boolean
  search_explicit_ask: boolean
  thread_search_provider: boolean
  worker_wake_and_revive: boolean
  fleet_worker_model_hotswitch: boolean
  fleet_saved_whale_revision_check: boolean
  account_connectors: boolean
  fleet_worker_expected_assignment: boolean
  plugin_expected_installation: boolean
  thread_file_scope: boolean
  [key: string]: Json | undefined
}

export type RuntimeEventEnvelope = {
  schema_version: number
  seq: number
  event: string
  kind: string
  thread_id: string
  turn_id: (string | null)
  item_id: (string | null)
  timestamp: string
  created_at?: string
  payload: Json
  [key: string]: Json | undefined
}

export type RuntimeExperimentalCapabilities = {
  environments: boolean
  [key: string]: Json | undefined
}

export type RuntimeImageInput = {
  mime: string
  dataBase64: string
}

export type ThreadLoadedListParams = {
  cursor?: (string | null)
  limit?: (number | null)
  [key: string]: Json | undefined
}

export type ThreadLoadedListResponse = {
  data: string[]
  nextCursor: (string | null)
  [key: string]: Json | undefined
}

export type ThreadSetNameParams = {
  threadId: string
  name: string
  [key: string]: Json | undefined
}

export type ThreadSetNameResponse = Record<string, never>

export type TurnEnvironmentParams = {
  environment_id: string
  cwd: string
  [key: string]: Json | undefined
}
