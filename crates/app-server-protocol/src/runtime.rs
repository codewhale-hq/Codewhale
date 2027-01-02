use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub mod watch_event;

pub const RUNTIME_EVENT_ENVELOPE_SCHEMA_VERSION: u32 = 1;
pub const RUNTIME_API_VERSION: &str = "1.0";

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FleetProfileDocumentKind {
    Profile,
    Fleet,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FleetProfileDocument {
    pub id: String,
    pub kind: FleetProfileDocumentKind,
    pub origin: String,
    pub path: Option<String>,
    pub text: String,
    pub revision: String,
    pub writable: bool,
    pub refusal_reason: Option<String>,
}

/// Maximum JSON input (including base64 expansion) for an image turn.
pub const MAX_RUNTIME_IMAGE_BODY_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_RUNTIME_IMAGES: usize = 10;
pub const MAX_RUNTIME_IMAGE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_RUNTIME_IMAGE_TOTAL_BYTES: usize = 5 * 1024 * 1024;

/// Inline bytes only: neither host paths nor remote URLs confer attachment authority.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuntimeImageInput {
    pub mime: String,
    pub data_base64: String,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeEventEnvelope {
    #[serde(default = "default_runtime_event_envelope_schema_version")]
    pub schema_version: u32,
    pub seq: u64,
    pub event: String,
    pub kind: String,
    pub thread_id: String,
    pub turn_id: Option<String>,
    pub item_id: Option<String>,
    pub timestamp: String,
    #[cfg_attr(
        feature = "schema",
        schemars(default, schema_with = "optional_string_schema")
    )]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    pub payload: Value,
    #[serde(default)]
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

fn default_runtime_event_envelope_schema_version() -> u32 {
    RUNTIME_EVENT_ENVELOPE_SCHEMA_VERSION
}

#[cfg(feature = "schema")]
fn optional_string_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
    if generator.contract().is_serialize() {
        generator.subschema_for::<String>()
    } else {
        generator.subschema_for::<Option<String>>()
    }
}

// ---------------------------------------------------------------------------
// Capability advertisement
// ---------------------------------------------------------------------------

/// Fixed capability map advertised by `GET /v1/runtime/info`.
///
/// All fields are required on serialization so clients can rely on the shape.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeCapabilities {
    /// Device client tokens have immutable watch/drive intent. Watch cannot
    /// mutate Runtime state, acquire control, or forward display input.
    #[serde(default)]
    pub client_token_intents: bool,
    #[serde(default)]
    pub account_session: bool,
    #[serde(default)]
    pub thread_remote_control: bool,
    #[serde(default)]
    pub computer_remote_control: bool,
    #[serde(default)]
    pub account_model_owner: bool,
    #[serde(default)]
    pub session_provider_keys: bool,
    pub threads: bool,
    #[serde(default)]
    pub thread_graph: bool,
    #[serde(default)]
    pub thread_child_outcomes: bool,
    #[serde(default)]
    pub thread_child_outcome_close: bool,
    #[serde(default)]
    pub thread_turn_expected_revision: bool,
    #[serde(default)]
    pub thread_pull_request_refs: bool,
    #[serde(default)]
    pub thread_create_idempotency: bool,
    #[serde(default)]
    pub exact_route_thread_create: bool,
    #[serde(default)]
    pub thread_idle_precondition: bool,
    #[serde(default)]
    pub thread_patch_undo_turn_id: bool,
    #[serde(default)]
    pub thread_model_hotswitch: bool,
    #[serde(default)]
    pub thread_scoped_reads: bool,
    /// Git stage, unstage, discard, commit, push and branch accept
    /// `?thread_id=` and act on that thread's workspace.
    #[serde(default)]
    pub thread_scoped_git_writes: bool,
    /// `PUT /v1/workspace/files` accepts `?thread_id=` and writes into that
    /// thread's workspace with the same confinement and revision rules.
    #[serde(default)]
    pub thread_scoped_file_writes: bool,
    /// `GET /v1/snapshots` and `POST /v1/snapshots/{id}/restore` accept
    /// `?thread_id=` and act on that thread's workspace.
    #[serde(default)]
    pub thread_scoped_snapshots: bool,
    /// `GET /v1/threads/{id}/terminals` lists the thread's live shells, and
    /// `/v1/threads/{id}/terminals/{terminal_id}/output|input|resize|kill`
    /// drive one by the identity the Engine issued it.
    #[serde(default)]
    pub thread_scoped_terminals: bool,
    /// `GET`/`POST /v1/worktrees` and `POST /v1/worktrees/remove`.
    #[serde(default)]
    pub worktrees: bool,
    #[serde(default)]
    pub job_operations: bool,
    /// Explicit per-thread shell opt-in is checked against loaded policy and
    /// cannot broaden a conversation while it has an active turn.
    #[serde(default)]
    pub thread_shell_consent: bool,
    #[serde(default)]
    pub thread_standing_context: bool,
    #[serde(default)]
    pub workspace_customizations: bool,
    pub turns: bool,
    /// `POST /v1/threads/{id}/turns` accepts a durable, thread-scoped
    /// `operation_key` and returns the original turn for exact retries.
    #[serde(default)]
    pub turn_operation_idempotency: bool,
    /// Read-only exact accepted-turn lookup by thread and operation key.
    #[serde(default)]
    pub turn_operation_lookup: bool,
    #[serde(default)]
    pub watch_event_turns: bool,
    #[serde(default)]
    pub structured_review_turns: bool,
    #[serde(default)]
    pub structured_review_version: u32,
    /// Automation patch/run/pause/resume honor `expected_revision` (409
    /// `revision_conflict` carrying `current_revision`); create/patch/run/pause/
    /// resume honor a bounded, persisted `Idempotency-Key`. Delete honors
    /// neither.
    #[serde(default)]
    pub automation_mutation_preconditions: bool,
    /// Bounded inline image inputs, persisted and replayed with their turn.
    #[serde(default)]
    pub turn_image_inputs: bool,
    /// Per-turn maxOutputTokens is validated and intersected with the route ceiling.
    #[serde(default)]
    pub turn_output_token_limit: bool,
    /// Account profile snapshots and Engine-owned constitution preview.
    #[serde(default)]
    pub profile_constitution: bool,
    pub turn_steer: bool,
    pub turn_interrupt: bool,
    pub event_replay: bool,
    pub external_tools: bool,
    pub environments: bool,
    pub worker_runtime: bool,
    #[serde(default)]
    pub fleet_run_create: bool,
    #[serde(default)]
    pub fleet_worker_provider_pins: bool,
    #[serde(default)]
    pub fleet_mission_board: bool,
    #[serde(default)]
    pub fleet_worker_model_pool: bool,
    #[serde(default)]
    pub fleet_selected_models: bool,
    #[serde(default)]
    pub thread_fleet_members: bool,
    /// Member starts are durable per `(store, thread, operation_key)`;
    /// `GET /v1/threads/{id}/members/operations/{operation_key}` reads them.
    #[serde(default)]
    pub thread_fleet_member_durable_operations_v1: bool,
    #[serde(default)]
    pub fleet_run_start: bool,
    #[serde(default)]
    pub fleet_event_replay: bool,
    #[serde(default)]
    pub fleet_event_stream: bool,
    #[serde(default)]
    pub fleet_local_target: bool,
    #[serde(default)]
    pub fleet_worker_thread_executor: bool,
    /// `GET/PUT/DELETE /v1/threads/{id}/goal` and the `complete`/`block`
    /// lifecycle actions are available.
    #[serde(default)]
    pub thread_goals: bool,
    /// `GET /v1/roles` lists the session roles a workspace and the personal
    /// folders resolve, `GET /v1/roles/{id}` resolves one, and `PUT` /
    /// `DELETE /v1/roles/{id}` create, replace or remove a Markdown role file.
    /// Thread records accept `role` / `role_text` at creation and before the
    /// first turn.
    #[serde(default)]
    pub session_roles: bool,
    /// `GET /v1/memory` and `GET /v1/memory/{id}` are available for
    /// bounded inspection of the native memory store.  `POST /v1/memory`
    /// and `DELETE /v1/memory` are also available (auth-gated via the
    /// standard route layer) for lifecycle controls.
    #[serde(default)]
    pub memory: bool,
    /// Whether the runtime supports create/update/enable/disable/reconnect/delete
    /// operations on MCP server configuration via the `POST|GET|PATCH|DELETE
    /// /v1/apps/mcp/servers` family of endpoints.
    #[serde(default)]
    pub mcp_server_management: bool,
    /// Skill lifecycle operations (install, update, uninstall, trust, audit)
    /// are available via the HTTP API.
    #[serde(default)]
    pub skill_lifecycle: bool,
    /// `GET /v1/skills/{name}` returns one skill's full body and routing
    /// metadata, so a client can compose an activation instruction for its
    /// next turn. `GET /v1/skills` rows also carry `invocation`, `aliases`,
    /// and `bundled_tier` routing fields when this flag is set.
    #[serde(default)]
    pub skill_detail: bool,
    /// Plugin bundle and marketplace lifecycle operations (list/detail,
    /// install/update/uninstall, trust/enable/disable/revoke, marketplace
    /// add/remove/install) are available via the `/v1/apps/plugins` and
    /// `/v1/apps/marketplaces` endpoint families.
    #[serde(default)]
    pub plugin_management: bool,
    /// Durable, workspace-scoped cross-task Agent Mail endpoints and events.
    #[serde(default)]
    pub agent_mail: bool,
    /// `GET /v1/threads/{id}/events` puts the durable `seq` on every journal
    /// frame as the SSE `id:` and resumes from a `Last-Event-ID` header, so a
    /// browser `EventSource` reconnects without a cursor in the query string.
    #[serde(default)]
    pub event_stream_resume: bool,
    /// `GET /v1/permissions/rules` lists the user `permissions.toml` rules
    /// with per-rule removal tokens, and `POST /v1/permissions/rules/remove`
    /// removes one for an owner caller.
    #[serde(default)]
    pub permission_rules: bool,
    /// `POST /v1/approvals/{id}` accepts `remember_scope: "workspace"`, which
    /// saves the exact repo-scoped allow rule to `permissions.toml`.
    #[serde(default)]
    pub approval_remember_workspace: bool,
    /// `GET /v1/approval-grants` lists active and suspended grants across
    /// threads.
    #[serde(default)]
    pub approval_grants_list: bool,
    #[serde(default)]
    pub search_consent: bool,
    #[serde(default)]
    pub search_explicit_ask: bool,
    #[serde(default)]
    pub thread_search_provider: bool,
    #[serde(default)]
    pub worker_wake_and_revive: bool,
    #[serde(default)]
    pub fleet_worker_model_hotswitch: bool,
    #[serde(default)]
    pub fleet_saved_whale_revision_check: bool,
    #[serde(default)]
    pub account_connectors: bool,
    #[serde(default)]
    pub fleet_worker_expected_assignment: bool,
    #[serde(default)]
    pub plugin_expected_installation: bool,
    #[serde(default)]
    pub thread_file_scope: bool,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalKind {
    ThirdPartySearch,
    AccountConnector,
}

/// Experimental opt-in flags advertised by `GET /v1/runtime/info`.
///
/// Fields are additive and default to `false` when omitted by older servers.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RuntimeExperimentalCapabilities {
    #[serde(default)]
    pub environments: bool,
}

// ---------------------------------------------------------------------------
// External Tool Bridge protocol types
// ---------------------------------------------------------------------------

/// Specification for a dynamic external tool registered by a runtime client.
///
/// Example JSON from the spec:
///
/// ```json
/// {
///   "namespace": "tau_bench",
///   "name": "get_reservation",
///   "description": "Look up an airline reservation.",
///   "input_schema": {
///     "type": "object",
///     "properties": {
///       "reservation_id": { "type": "string" }
///     },
///     "required": ["reservation_id"],
///     "additionalProperties": false
///   }
/// }
/// ```
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DynamicToolSpec {
    /// Optional namespace that groups related tools (e.g. `"tau_bench"`).
    /// When present, the runtime may expose the tool as
    /// `<namespace>::<name>` to the model.
    #[cfg_attr(
        feature = "schema",
        schemars(default, schema_with = "optional_string_schema")
    )]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,

    /// Short tool name. Combined with `namespace` it forms a unique tool id.
    pub name: String,

    /// Human-readable description exposed to the model.
    pub description: String,

    /// JSON Schema describing the tool's input parameters.
    pub input_schema: Value,

    /// If true, the runtime may defer schema validation / tool loading until
    /// the model actually calls the tool.
    ///
    /// Defaults to `false` so that older clients omitting this field still
    /// behave the same way.
    #[serde(default)]
    pub defer_loading: bool,
}

/// Lifecycle status of a dynamic tool item shown in thread detail and event
/// payloads.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DynamicToolItemStatus {
    InProgress,
    Completed,
    Failed,
}

/// Parameters identifying a dynamic tool call request emitted by the runtime.
///
/// This is the typed payload for `tool_call.requested` events and also the
/// natural identifier used when the runtime looks up a pending call.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DynamicToolCallParams {
    pub thread_id: String,
    pub turn_id: String,
    pub call_id: String,

    /// Optional namespace that was registered with the tool.
    #[cfg_attr(
        feature = "schema",
        schemars(default, schema_with = "optional_string_schema")
    )]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,

    /// Tool name that the model invoked.
    pub tool: String,

    /// Arguments supplied by the model, validated against `input_schema`.
    pub arguments: Value,
}

/// Result submitted by a runtime client after executing a dynamic tool.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DynamicToolCallResult {
    /// Whether the client-side tool execution succeeded.
    pub success: bool,

    /// Content fragments returned by the tool.
    ///
    /// Defaults to an empty vector when omitted so clients can send a minimal
    /// `{ "success": false }` payload.
    #[serde(default)]
    pub content: Vec<DynamicToolCallContent>,
}

/// A single content fragment inside a [`DynamicToolCallResult`].
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DynamicToolCallContent {
    InputText { text: String },
    InputImage { image_url: String },
}

// ---------------------------------------------------------------------------
// Environment targeting protocol types
// ---------------------------------------------------------------------------

/// Environment target selected for a turn's shell/filesystem work.
///
/// Example JSON:
///
/// ```json
/// {
///   "environment_id": "local",
///   "cwd": "/workspace"
/// }
/// ```
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TurnEnvironmentParams {
    pub environment_id: String,
    pub cwd: PathBuf,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn dynamic_tool_spec_roundtrip() {
        let spec = DynamicToolSpec {
            namespace: Some("tau_bench".into()),
            name: "get_reservation".into(),
            description: "Look up an airline reservation.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "reservation_id": { "type": "string" }
                },
                "required": ["reservation_id"],
                "additionalProperties": false
            }),
            defer_loading: false,
        };

        let serialized = serde_json::to_string(&spec).unwrap();
        let deserialized: DynamicToolSpec = serde_json::from_str(&serialized).unwrap();
        assert_eq!(spec, deserialized);
    }

    #[test]
    fn dynamic_tool_spec_omits_defer_loading_defaults_false() {
        let json = r#"{
            "namespace": "tau_bench",
            "name": "get_reservation",
            "description": "Look up an airline reservation.",
            "input_schema": { "type": "object" }
        }"#;

        let spec: DynamicToolSpec = serde_json::from_str(json).unwrap();
        assert_eq!(spec.namespace, Some("tau_bench".into()));
        assert_eq!(spec.name, "get_reservation");
        assert!(!spec.defer_loading);
    }

    #[test]
    fn dynamic_tool_item_status_snake_case() {
        assert_eq!(
            serde_json::to_string(&DynamicToolItemStatus::InProgress).unwrap(),
            "\"in_progress\""
        );
        assert_eq!(
            serde_json::from_str::<DynamicToolItemStatus>("\"completed\"").unwrap(),
            DynamicToolItemStatus::Completed
        );
        assert_eq!(
            serde_json::from_str::<DynamicToolItemStatus>("\"failed\"").unwrap(),
            DynamicToolItemStatus::Failed
        );
    }

    #[test]
    fn dynamic_tool_call_params_roundtrip() {
        let params = DynamicToolCallParams {
            thread_id: "thr_123".into(),
            turn_id: "turn_456".into(),
            call_id: "call_abc".into(),
            namespace: Some("tau_bench".into()),
            tool: "get_reservation".into(),
            arguments: json!({ "reservation_id": "ABC123" }),
        };

        let serialized = serde_json::to_string(&params).unwrap();
        let deserialized: DynamicToolCallParams = serde_json::from_str(&serialized).unwrap();
        assert_eq!(params, deserialized);
    }

    #[test]
    fn dynamic_tool_call_content_roundtrip() {
        let content = vec![
            DynamicToolCallContent::InputText {
                text: "{\"status\":\"confirmed\"}".into(),
            },
            DynamicToolCallContent::InputImage {
                image_url: "http://example.com/receipt.png".into(),
            },
        ];

        let value = serde_json::to_value(&content).unwrap();
        let deserialized: Vec<DynamicToolCallContent> = serde_json::from_value(value).unwrap();
        assert_eq!(content, deserialized);

        // Verify the exact JSON tag names expected by the spec.
        assert_eq!(
            serde_json::to_string(&DynamicToolCallContent::InputText { text: "x".into() }).unwrap(),
            r#"{"type":"input_text","text":"x"}"#
        );
        assert_eq!(
            serde_json::to_string(&DynamicToolCallContent::InputImage {
                image_url: "y".into()
            })
            .unwrap(),
            r#"{"type":"input_image","image_url":"y"}"#
        );
    }

    #[test]
    fn dynamic_tool_call_result_defaults_empty_content() {
        let json = r#"{ "success": false }"#;
        let result: DynamicToolCallResult = serde_json::from_str(json).unwrap();
        assert!(!result.success);
        assert!(result.content.is_empty());
    }

    #[test]
    fn dynamic_tool_call_result_roundtrip_with_content() {
        let result = DynamicToolCallResult {
            success: true,
            content: vec![DynamicToolCallContent::InputText {
                text: "done".into(),
            }],
        };

        let serialized = serde_json::to_string(&result).unwrap();
        let deserialized: DynamicToolCallResult = serde_json::from_str(&serialized).unwrap();
        assert_eq!(result, deserialized);
    }

    #[test]
    fn turn_environment_params_roundtrip() {
        let env = TurnEnvironmentParams {
            environment_id: "local".into(),
            cwd: PathBuf::from("/workspace"),
        };

        let serialized = serde_json::to_string(&env).unwrap();
        let deserialized: TurnEnvironmentParams = serde_json::from_str(&serialized).unwrap();
        assert_eq!(env, deserialized);

        // Verify JSON from the spec deserializes directly.
        let from_spec = r#"{
            "environment_id": "local",
            "cwd": "/workspace"
        }"#;
        let parsed: TurnEnvironmentParams = serde_json::from_str(from_spec).unwrap();
        assert_eq!(parsed.environment_id, "local");
        assert_eq!(parsed.cwd, PathBuf::from("/workspace"));
    }

    #[test]
    fn runtime_capabilities_serializes_expected_shape() {
        let caps = RuntimeCapabilities {
            client_token_intents: true,
            turn_output_token_limit: false,
            profile_constitution: false,
            account_session: true,
            thread_remote_control: true,
            computer_remote_control: true,
            account_model_owner: false,
            session_provider_keys: false,
            threads: true,
            thread_graph: true,
            thread_child_outcomes: true,
            thread_child_outcome_close: true,
            thread_turn_expected_revision: true,
            thread_pull_request_refs: true,
            thread_create_idempotency: true,
            exact_route_thread_create: true,
            thread_idle_precondition: true,
            thread_patch_undo_turn_id: true,
            thread_model_hotswitch: true,
            thread_scoped_reads: true,
            thread_scoped_git_writes: true,
            thread_scoped_file_writes: true,
            thread_scoped_snapshots: true,
            thread_scoped_terminals: true,
            worktrees: true,
            job_operations: true,
            thread_shell_consent: true,
            thread_standing_context: true,
            workspace_customizations: true,
            turns: true,
            turn_operation_idempotency: true,
            turn_operation_lookup: true,
            watch_event_turns: true,
            structured_review_turns: true,
            structured_review_version: 2,
            automation_mutation_preconditions: true,
            turn_image_inputs: true,
            turn_steer: true,
            turn_interrupt: true,
            event_replay: true,
            external_tools: false,
            environments: false,
            worker_runtime: false,
            fleet_run_create: true,
            fleet_worker_provider_pins: true,
            fleet_mission_board: true,
            fleet_worker_model_pool: true,
            fleet_selected_models: true,
            thread_fleet_members: true,
            thread_fleet_member_durable_operations_v1: true,
            fleet_run_start: true,
            fleet_event_replay: true,
            fleet_event_stream: true,
            fleet_local_target: true,
            fleet_worker_thread_executor: true,
            thread_goals: true,
            session_roles: true,
            memory: true,
            mcp_server_management: false,
            skill_lifecycle: false,
            skill_detail: false,
            plugin_management: false,
            agent_mail: true,
            event_stream_resume: true,
            permission_rules: true,
            approval_remember_workspace: true,
            approval_grants_list: true,
            search_consent: true,
            search_explicit_ask: true,
            thread_search_provider: true,
            worker_wake_and_revive: true,
            fleet_worker_model_hotswitch: true,
            fleet_saved_whale_revision_check: true,
            account_connectors: true,
            fleet_worker_expected_assignment: true,
            plugin_expected_installation: true,
            thread_file_scope: true,
        };
        let value = serde_json::to_value(&caps).unwrap();
        let obj = value.as_object().unwrap();
        assert_eq!(obj.get("client_token_intents"), Some(&json!(true)));
        let mut legacy_consent = value.clone();
        let legacy = legacy_consent.as_object_mut().unwrap();
        assert_eq!(legacy.remove("search_explicit_ask"), Some(json!(true)));
        assert_eq!(legacy.remove("thread_search_provider"), Some(json!(true)));
        let legacy = serde_json::from_value::<RuntimeCapabilities>(legacy_consent).unwrap();
        assert!(legacy.search_consent);
        assert!(!legacy.search_explicit_ask);
        assert!(!legacy.thread_search_provider);
        let mut legacy_intents = value.clone();
        legacy_intents
            .as_object_mut()
            .unwrap()
            .remove("client_token_intents");
        assert!(
            !serde_json::from_value::<RuntimeCapabilities>(legacy_intents)
                .unwrap()
                .client_token_intents
        );
        assert_eq!(obj.get("threads").unwrap(), &json!(true));
        assert_eq!(obj.get("thread_patch_undo_turn_id"), Some(&json!(true)));
        let mut legacy_patch_undo = value.clone();
        legacy_patch_undo
            .as_object_mut()
            .unwrap()
            .remove("thread_patch_undo_turn_id");
        assert!(
            !serde_json::from_value::<RuntimeCapabilities>(legacy_patch_undo)
                .unwrap()
                .thread_patch_undo_turn_id
        );
        assert_eq!(obj.get("thread_shell_consent"), Some(&json!(true)));
        assert!(
            serde_json::from_value::<RuntimeCapabilities>(value.clone())
                .unwrap()
                .thread_shell_consent
        );
        let mut legacy_shell = value.clone();
        legacy_shell
            .as_object_mut()
            .unwrap()
            .remove("thread_shell_consent");
        assert!(
            !serde_json::from_value::<RuntimeCapabilities>(legacy_shell)
                .unwrap()
                .thread_shell_consent
        );

        assert_eq!(obj.get("account_session").unwrap(), &json!(true));
        assert_eq!(obj.get("turn_operation_idempotency").unwrap(), &json!(true));
        assert_eq!(obj.get("turn_operation_lookup").unwrap(), &json!(true));
        assert_eq!(obj.get("watch_event_turns").unwrap(), &json!(true));
        let mut watch_legacy = value.clone();
        watch_legacy
            .as_object_mut()
            .unwrap()
            .remove("watch_event_turns");
        assert!(
            !serde_json::from_value::<RuntimeCapabilities>(watch_legacy)
                .unwrap()
                .watch_event_turns
        );
        let mut without_lookup = value.clone();
        without_lookup
            .as_object_mut()
            .unwrap()
            .remove("turn_operation_lookup");
        assert!(
            !serde_json::from_value::<RuntimeCapabilities>(without_lookup)
                .unwrap()
                .turn_operation_lookup
        );
        assert_eq!(obj.get("turn_image_inputs").unwrap(), &json!(true));
        let mut legacy = value.clone();
        legacy.as_object_mut().unwrap().remove("turn_image_inputs");
        assert!(
            !serde_json::from_value::<RuntimeCapabilities>(legacy)
                .unwrap()
                .turn_image_inputs
        );
        assert_eq!(obj.get("external_tools").unwrap(), &json!(false));
        assert!(obj.contains_key("worker_runtime"));
        assert_eq!(obj.get("fleet_run_create").unwrap(), &json!(true));
        assert_eq!(obj.get("fleet_event_stream").unwrap(), &json!(true));
        assert_eq!(obj.get("thread_goals").unwrap(), &json!(true));
        assert_eq!(obj.get("thread_scoped_file_writes"), Some(&json!(true)));
        let mut legacy_file_writes = value.clone();
        legacy_file_writes
            .as_object_mut()
            .unwrap()
            .remove("thread_scoped_file_writes");
        assert!(
            !serde_json::from_value::<RuntimeCapabilities>(legacy_file_writes)
                .unwrap()
                .thread_scoped_file_writes
        );
        assert_eq!(obj.get("memory").unwrap(), &json!(true));
        assert_eq!(obj.get("plugin_management").unwrap(), &json!(false));
        assert_eq!(obj.get("agent_mail").unwrap(), &json!(true));
    }

    #[test]
    fn runtime_event_envelope_schema_version_default() {
        let json = r#"{
            "seq": 1,
            "event": "test",
            "kind": "test",
            "thread_id": "thr_1",
            "timestamp": "2026-06-12T00:00:00Z",
            "payload": {}
        }"#;
        let envelope: RuntimeEventEnvelope = serde_json::from_str(json).unwrap();
        assert_eq!(
            envelope.schema_version,
            RUNTIME_EVENT_ENVELOPE_SCHEMA_VERSION
        );
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeEmpty {}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeThreadList {
    pub include_archived: Option<bool>,
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeThreadId {
    pub thread_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeCreateThread {
    pub body: NativeCreateThreadBody,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeCreateThreadBody {
    pub operation_key: String,
    pub model: Option<String>,
    pub model_provider: Option<String>,
    pub model_provider_id: Option<String>,
    pub reasoning_effort: Option<String>,
    pub mode: Option<NativeThreadMode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeUpdateThread {
    pub thread_id: String,
    pub body: NativeUpdateThreadBody,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeUpdateThreadBody {
    pub title: Option<String>,
    pub archived: Option<bool>,
    pub expected_idle: Option<bool>,
    pub model: Option<String>,
    pub model_provider: Option<String>,
    pub model_provider_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeProviderModels {
    pub provider: String,
    pub provider_id: Option<String>,
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeStartTurn {
    pub thread_id: String,
    pub body: NativeStartTurnBody,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeStartTurnBody {
    pub operation_key: String,
    pub prompt: String,
    pub images: Option<Vec<RuntimeImageInput>>,
    pub allowed_tools: Option<Vec<String>>,
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
    pub model_provider: Option<String>,
    pub model_provider_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeInterruptTurn {
    pub thread_id: String,
    pub turn_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeApproval {
    pub approval_id: String,
    pub thread_id: String,
    pub turn_id: String,
    pub tool_call_id: Option<String>,
    pub decision: NativeApprovalDecision,
    pub remember: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeSubscribe {
    pub thread_id: String,
    pub since_seq: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeUnsubscribe {
    pub subscription_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeCreateAutomation {
    pub operation_key: String,
    pub body: NativeCreateAutomationBody,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeCreateAutomationBody {
    pub name: String,
    pub prompt: String,
    pub rrule: String,
    pub destination_thread_id: String,
    pub model: Option<String>,
    pub model_provider: Option<String>,
    pub model_provider_id: Option<String>,
    pub status: Option<NativeAutomationStatus>,
    pub auto_approve: Option<bool>,
    pub trust_mode: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeAutomationAction {
    pub automation_id: String,
    pub expected_revision: u64,
    pub operation_key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeApprovalDecision {
    Allow,
    Deny,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeAutomationStatus {
    Active,
    Paused,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeThreadMode {
    Plan,
    Agent,
}

pub const NATIVE_RUNTIME_CAPABILITY: &str = "native_runtime_v1";
pub const NATIVE_RUNTIME_METHODS: &[&str] = &[
    "runtime/capabilities",
    "runtime/threads/list",
    "runtime/thread/read",
    "runtime/thread/create",
    "runtime/thread/update",
    "runtime/providers/list",
    "runtime/provider/models",
    "runtime/turn/start",
    "runtime/turn/interrupt",
    "runtime/approval/decide",
    "runtime/events/subscribe",
    "runtime/events/unsubscribe",
    "runtime/account/status",
    "runtime/automations/list",
    "runtime/automation/create",
    "runtime/automation/pause",
    "runtime/automation/resume",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", deny_unknown_fields)]
pub enum NativeRuntimeRequest {
    #[serde(rename = "runtime/capabilities")]
    Capabilities(NativeEmpty),
    #[serde(rename = "runtime/threads/list")]
    ListThreads(NativeThreadList),
    #[serde(rename = "runtime/thread/read")]
    ReadThread(NativeThreadId),
    #[serde(rename = "runtime/thread/create")]
    CreateThread(NativeCreateThread),
    #[serde(rename = "runtime/thread/update")]
    UpdateThread(NativeUpdateThread),
    #[serde(rename = "runtime/providers/list")]
    Providers(NativeEmpty),
    #[serde(rename = "runtime/provider/models")]
    ProviderModels(NativeProviderModels),
    #[serde(rename = "runtime/turn/start")]
    StartTurn(NativeStartTurn),
    #[serde(rename = "runtime/turn/interrupt")]
    InterruptTurn(NativeInterruptTurn),
    #[serde(rename = "runtime/approval/decide")]
    DecideApproval(NativeApproval),
    #[serde(rename = "runtime/events/subscribe")]
    Subscribe(NativeSubscribe),
    #[serde(rename = "runtime/events/unsubscribe")]
    Unsubscribe(NativeUnsubscribe),
    #[serde(rename = "runtime/account/status")]
    AccountStatus(NativeEmpty),
    #[serde(rename = "runtime/automations/list")]
    ListAutomations(NativeEmpty),
    #[serde(rename = "runtime/automation/create")]
    CreateAutomation(NativeCreateAutomation),
    #[serde(rename = "runtime/automation/pause")]
    PauseAutomation(NativeAutomationAction),
    #[serde(rename = "runtime/automation/resume")]
    ResumeAutomation(NativeAutomationAction),
}
