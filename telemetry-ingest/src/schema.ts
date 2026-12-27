/**
 * The published Codewhale telemetry schema, transcribed from `docs/TELEMETRY.md`
 * and enforced as a **closed** field set.
 *
 * The doc is the promise; this file is the enforcement. `test/schema-doc.test.ts`
 * parses the field names and enum spellings back out of `docs/TELEMETRY.md` and
 * asserts set equality against the constants below, so a doc that grows a field
 * this validator does not know — or a validator that grows a field the doc does
 * not publish — fails the build rather than quietly accepting new data.
 *
 * Why closed rather than "ignore what we don't recognise": a future client bug
 * that starts attaching a path, a prompt, or a provider table name must be
 * refused by the server, not stored. Unknown key anywhere in the batch rejects
 * the whole batch. There is no sanitising path — a payload the schema cannot
 * account for is not made safe by editing it, which is the same rule
 * `Event::is_bounded` applies on the client's drain path.
 */

/** `SCHEMA_VERSION` in `crates/telemetry/src/event.rs`. */
export const SCHEMA_VERSION = 4;

/** Notice-v5 batches without `model_usage`, `tool_usage` or the `ci` source. */
export const V3_SCHEMA_VERSION = 3;

export const V6_SCHEMA_VERSION = 6;

export const LOCAL_SCHEMA_VERSION = 7;
export const LOCAL_NOTICE_VERSION = 9;
export const KNOWN_SCHEMA_VERSIONS = [1, 2, 3, 4, 5, 6, 7] as const;
export const LOCAL_SURFACES = [
  "tui", "exec", "serve", "mcp-server", "desktop", "web-app", "vscode-extension",
] as const;
export const PICKER_SURFACES = ["tui", "desktop", "web-app"] as const;
export const SHELL_SURFACES = ["desktop", "web-app"] as const;
export const LOCAL_MIN_EVENTS = 1;
export const LOCAL_MAX_EVENTS = 32;
export const MAX_MODEL_OUTCOMES = 16;
export const MAX_FEEDBACK_RESPONSES = 4;
export const MAX_DAYS_AGO = 7;
export const MAX_GAP_DAYS = 31;
export const MAX_AGE_DAYS = 31;
export const PICKER_COUNTER_FIELDS = ["opens", "selections"] as const;
export const MAX_PICKER_OPENS = 200;
export const LOCAL_MAX_VERSION_MAJOR = 99;
export const LOCAL_MAX_VERSION_MINOR = 999;
export const LOCAL_MAX_VERSION_PATCH = 999;
export const LOCAL_MAX_COUNTER = 1_000_000;

export const RUN_CLASSES = ["interactive", "automation", "service", "ci", "dev", "internal"] as const;
export const LEVELS = ["launch", "engaged"] as const;
export const SCOPES = ["home", "surface"] as const;
export const STAGES = ["first_launch", "model_ready", "first_turn_submitted", "first_turn_ok"] as const;
export const ELAPSED = ["lt_5m", "5_60m", "1_24h", "1_7d", "gte_7d"] as const;
export const FAILED_BEFORE = ["0", "1_2", "3_plus"] as const;
export const FEATURES = [
  "agent", "fleet", "workflow", "mcp", "skills", "code_mode", "web_search",
  "memory", "automations", "plan", "review", "hooks", "plugins",
] as const;
export const FEATURE_STAGES = ["first", "repeat", "returning"] as const;
export const PROMPTS = ["did_that_fix_it", "was_this_helpful", "setup_blocker"] as const;
export const ANSWERS = ["yes", "no", "skip", "ignored", "never_ask"] as const;
export const REASONS = ["setup", "slow", "wrong_result", "permissions", "confusing", "other"] as const;

export const OUTCOME_COUNTER_FIELDS = [
  "sessions", "sessions_with_turn", "sessions_ended_on_failure",
  "turns_submitted", "turns_ok", "turns_failed", "turns_interrupted",
  "auto_retries", "turns_ok_after_retry",
  "recovered_provider", "repeat_failure_provider", "unresolved_provider",
  "recovered_network", "repeat_failure_network", "unresolved_network",
  "recovered_auth", "repeat_failure_auth", "unresolved_auth",
  "recovered_other", "repeat_failure_other", "unresolved_other",
  "ttft_lt_1s", "ttft_1_3s", "ttft_3_10s", "ttft_gte_10s",
  "first_response_lt_30s", "first_response_30_120s", "first_response_2_10m",
  "first_response_gte_10m", "first_response_none",
  "tool_calls", "tool_errors", "tool_errors_recovered", "tool_cancelled",
  "code_mode_offered", "code_mode_used", "code_mode_succeeded",
] as const;

export const MODEL_OUTCOME_COUNTER_FIELDS = [
  "turns_ok", "turns_failed", "turns_interrupted", "auto_retries",
  "ttft_lt_1s", "ttft_1_3s", "ttft_3_10s", "ttft_gte_10s",
  "wall_lt_5s", "wall_5_30s", "wall_30_120s", "wall_gte_120s",
] as const;

export const SHELL_COUNTER_FIELDS = [
  "window_ready", "first_run_view", "engine_blocked_view", "engine_blocked_recovered",
  "model_setup_started", "model_setup_done", "sign_in_ok", "sign_in_failed",
  "workspace_opened", "session_created", "message_sent", "steer_sent",
  "reply_ok", "reply_failed", "reply_interrupted",
  "reply_wait_lt_10s", "reply_wait_10_30s", "reply_wait_30_120s", "reply_wait_gte_120s",
  "retry_clicked", "retry_recovered", "settings_opened", "privacy_settings_opened",
  "model_picker_opened", "model_selected", "fleet_opened", "fleet_mission_created",
  "plugins_opened", "skills_opened", "connectors_opened", "automations_opened",
  "feedback_opened", "feedback_submitted",
] as const;

export const OUTCOME_OS_COUNTER_FIELDS = [
  "sessions", "sessions_with_turn", "sessions_ended_on_failure",
  "turns_submitted", "turns_ok", "turns_failed", "turns_interrupted",
  "tool_calls", "tool_errors",
] as const;

export const SHELL_OS_COUNTER_FIELDS = [
  "window_ready", "first_run_view", "engine_blocked_view", "engine_blocked_recovered",
  "model_setup_started", "model_setup_done", "message_sent", "reply_ok", "reply_failed",
] as const;

export const HEALTH_COUNTER_FIELDS = [
  "flush_ok", "flush_failed", "events_dropped", "spools_recovered",
  "spools_expired", "reports_expired", "restart_loop_suppressed",
] as const;

export const LOCAL_EVENT_FIELDS: Readonly<Record<string, readonly string[]>> = {
  activity_day: ["event", "scope", "level", "run_class", "days_ago", "gap_days", "age_days"],
  activation: ["event", "stage", "run_class", "days_ago", "elapsed", "failed_before"],
  feature_day: ["event", "run_class", "days_ago", "features"],
  outcome_usage: ["event", "run_class", "counters"],
  model_outcome: ["event", "provider", "model", "counters"],
  provider_picker_usage: ["event", "counters"],
  shell_usage: ["event", "counters"],
  feedback_response: ["event", "prompt", "answer", "reason"],
  client_health: ["event", "counters"],
};

export const LOCAL_EVENT_NAMES = Object.keys(LOCAL_EVENT_FIELDS);

export const LOCAL_SINGLETON_EVENTS = [
  "outcome_usage", "provider_picker_usage", "shell_usage", "client_health",
] as const;

export const FUNNEL_SCHEMA_VERSION = 5;
export const FUNNEL_NOTICE_VERSION = 7;
export const FUNNEL_COUNTER_FIELDS = [
  "home_view", "install_view", "quickstart_view", "contribute_view",
  "install_intent", "install_confirmed", "star_exit", "issue_exit",
  "help_wanted_exit", "guide_exit", "docs_search", "docs_search_empty",
  "docs_search_result", "quickstart_confirmed",
] as const;

/** Disclosed default-on policy, not a record of human acceptance. */
export const NOTICE_VERSION = 6;

export const V6_NOTICE_VERSION = 8;

/** The notice version schema v3 batches carry. */
export const V3_NOTICE_VERSION = 5;

export const CONSENT_VERSION = 4;

/** `BATCH_MAX_EVENTS` in `crates/telemetry/src/actor.rs`. */
export const BATCH_MAX_EVENTS = 200;

/** `BATCH_MAX_BYTES` in `crates/telemetry/src/actor.rs` — the event budget. */
export const BATCH_MAX_BYTES = 64 * 1024;

/**
 * Hard body cap, computed rather than guessed.
 *
 * The client assembles at most `BATCH_MAX_EVENTS` (200) buffered lines totalling
 * at most `BATCH_MAX_BYTES` (65536) bytes — `actor::parse_events` breaks
 * *before* appending a line that would cross either bound, so both are ceilings,
 * and the batch is re-serialized by the same `serde` impl that wrote the lines,
 * so the event bytes on the wire equal the bytes on disk. On top of that the
 * envelope costs:
 *
 * - ~200 bytes of fixed keys and JSON punctuation,
 * - ~175 bytes of envelope values (`sent_at` 20, `install_id` 36,
 *   `app_version` <= 64, `git_sha` 12, and four short enums),
 * - 199 commas between the 200 events.
 *
 * 65536 + 200 + 175 + 199 = 66110 bytes is therefore the true maximum a
 * conforming client can send. 72 KiB leaves ~11% headroom for a future envelope
 * field without leaving room for a payload that is a different shape entirely.
 *
 * The disk rings (`buffer::MAX_EVENTS` = 512, `buffer::MAX_BYTES` = 256 KiB) are
 * larger, but they are the *storage* cap: a 512-record ring drains as three
 * batches, never as one 256 KiB POST.
 */
export const MAX_BODY_BYTES = 72 * 1024;

/**
 * Server-side length ceiling for the two version strings.
 *
 * `docs/TELEMETRY.md` pins their *shape*
 * (`^\d+\.\d+\.\d+(-[0-9A-Za-z.]+)?$`) but not their length — a pre-release
 * suffix is unbounded in the published regex. INFERRED, not published: 64 bytes
 * is far past any real Cargo version and stops the one envelope field with an
 * open tail from becoming a free-form string slot.
 */
export const MAX_VERSION_LEN = 64;

/**
 * Server-side length ceiling for a reduced panic site. INFERRED: the published
 * rule is a charset, not a length. Real sites are well under 120 bytes.
 */
export const MAX_PANIC_SITE_LEN = 256;

/**
 * Server-side cardinality ceiling for `providers`. INFERRED: the published rule
 * closes the *value* space via `ProviderKind::as_str()`, not the array length.
 */
export const MAX_PROVIDERS = 32;

// ------------------------------------------------------------- enum spellings

/** `Surface::as_str` — the surface that produced the batch. */
export const SURFACES = [
  "tui",
  "exec",
  "cli",
  "app-server",
  "mcp-server",
  "serve",
  "website",
  "web-app",
  "desktop",
  "control-plane",
  // A VS Code-family extension client: deliberately generic, the way "web-app"
  // and "desktop" are. The editor's own name and version are not collected.
  // Appended, never inserted: `LEGACY_SURFACES` below is `slice(0, 6)`, and v1
  // must keep refusing every surface that was not in the runtime whitelist.
  "vscode-extension",
] as const;

const LEGACY_SURFACES = SURFACES.slice(0, 6);

/** `Os::as_str`. */
export const OSES = [
  "linux",
  "macos",
  "windows",
  "freebsd",
  "android",
  "other",
] as const;

/** `Arch::as_str`. */
export const ARCHES = ["x86_64", "aarch64", "other"] as const;

/** `Libc::as_str`. */
export const LIBCS = ["gnu", "musl", "none"] as const;

/** `InstallKind::as_str`. */
export const INSTALL_KINDS = ["install", "upgrade", "downgrade"] as const;

/** `SessionSource::as_str`. */
export const SESSION_SOURCES = [
  "interactive",
  "resume",
  "fork",
  "api",
  "unknown",
  "ci",
] as const;

export const V6_ONLY_SESSION_SOURCES = ["fleet_worker", "agent", "scripted"] as const;
export const V6_SESSION_SOURCES = [...SESSION_SOURCES, ...V6_ONLY_SESSION_SOURCES] as const;

export const INSTALL_AGES = ["new_today", "under_week", "older"] as const;

/** `DurationBucket` wire spellings. */
export const DURATION_BUCKETS = [
  "lt_1m",
  "1m_10m",
  "10m_60m",
  "gt_60m",
] as const;

/** `ExitClass::as_str`. */
export const EXIT_CLASSES = ["clean", "signal", "panic", "error"] as const;

export const V6_EXIT_CLASSES = [...EXIT_CLASSES, "unclean"] as const;

/** `ColdStartBucket` wire spellings. */
export const COLD_START_BUCKETS = [
  "lt_250",
  "250_1000",
  "1000_3000",
  "gte_3000",
] as const;

// ------------------------------------------------------------------ field sets

/** `Batch::FIELDS`, in declaration order. */
export const ENVELOPE_FIELDS = [
  "schema_version",
  "notice_version",
  "sent_at",
  "install_id",
  "app_version",
  "git_sha",
  "surface",
  "os",
  "arch",
  "libc",
  "tty",
  "events",
] as const;

/** The unchanged v1 contract never establishes processor consent. */
export const LEGACY_ENVELOPE_FIELDS = ENVELOPE_FIELDS.filter((field) => field !== "notice_version");
/** V2 retains its original explicit-consent meaning and closed field set. */
export const V2_ENVELOPE_FIELDS = [...LEGACY_ENVELOPE_FIELDS, "consent_version"];

/** Aggregate product interactions; no page, account, session, or tool identifiers. */
export const PRODUCT_COUNTER_FIELDS = [
  "page_view", "docs_view", "install_copy", "download", "signup", "login",
  "session_create", "session_resume", "turn_submit", "turn_complete",
  "settings_open", "integration_connect", "error_shown",
] as const;

/** Anonymous operator-consented service health aggregates. */
export const OPERATIONS_FIELDS = [
  "requests", "errors", "duration_ms_total", "duration_ms_max", "probes", "probes_failed",
] as const;

/** `ModelCounters::FIELDS`; turn counts are u32, token counts u64. */
export const MODEL_COUNTER_FIELDS = [
  "turns_ok",
  "turns_failed",
  "turns_interrupted",
  "input_tokens",
  "output_tokens",
  "cache_read_tokens",
  "cache_write_tokens",
] as const;

export const MODEL_COUNTER_FIELDS_V6_EXTRA = [
  "requests",
  "reasoning_tokens",
  "generation_secs",
] as const;

export const V6_MODEL_COUNTER_FIELDS = [
  ...MODEL_COUNTER_FIELDS,
  ...MODEL_COUNTER_FIELDS_V6_EXTRA,
] as const;

export const CONTEXT_FIELDS = ["lt_32k", "32k_128k", "128k_256k", "gte_256k"] as const;

/** Every name a shipped `event::TOOL_NAMES` held, plus the `mcp` and `other` buckets. */
export const TOOL_NAMES = [
  "agent", "apply_patch", "authenticate", "automation_adopt", "automation_create",
  "automation_delete", "automation_list", "automation_pause", "automation_read",
  "automation_resume", "automation_run", "automation_update", "bash",
  "code_execution", "context_archive_get", "context_archive_search", "create_goal",
  "diagnostics", "edit", "edit_file", "exec_shell", "execute_tools", "fetch_url",
  "file_search", "fim_edit", "finance", "get_goal", "git_blame", "git_commit_plan",
  "git_diff", "git_fetch", "git_log", "git_merge_tree", "git_review_scope",
  "git_show", "git_status", "github_close_issue", "github_close_pr", "github_comment",
  "github_issue_context", "github_pr_context", "github_report_draft",
  "github_report_read", "grep_files", "handle_read", "image_ocr", "js_execution",
  "list_dir", "load_skill", "lsp", "memory_get", "memory_search", "note", "notify",
  "pandoc_convert", "pr_attempt_list", "pr_attempt_preflight", "pr_attempt_read",
  "pr_attempt_record", "present", "project_map", "read", "read_file", "read_media",
  "remember", "request_plugin_install", "request_user_input", "retrieve_tool_result",
  "revert_turn", "review", "rlm", "run_tests", "run_verifiers", "send_later",
  "session_get", "session_search", "show_data", "speech", "start_mcp_server",
  "task_cancel", "task_create", "task_gate_run", "task_list", "task_read",
  "task_shell_wait", "terminal_cancel", "terminal_reset", "terminal_run",
  "terminal_send", "terminal_wait", "todo_write", "tool_search", "tui_help",
  "update_goal", "update_plan", "validate_data", "verify", "wait_for_dev_server",
  "web.run", "web_search", "workflow", "write", "write_file", "mcp", "other",
] as const;

/** `Counters::FIELDS`, in declaration order. */
export const COUNTER_FIELDS = [
  "turns",
  "tool_calls",
  "fleet_dispatch",
  "workflow_run",
  "subagent_spawn",
  "mcp_server_connected",
  "memory_search",
  "approval_modal_shown",
  "approval_auto_allowed",
  "command_palette_open",
] as const;

/** `Errors::FIELDS`, in declaration order. */
export const ERROR_FIELDS = [
  "auth_preflight_failed",
  "provider_http_4xx",
  "provider_http_5xx",
  "tool_denied_by_policy",
  "tool_timeout",
  "network_error",
] as const;

/** `TurnWall::FIELDS`, in wire spelling and declaration order. */
export const TURN_WALL_FIELDS = [
  "lt_5s",
  "5_30s",
  "30_120s",
  "gte_120s",
] as const;

/**
 * Every event variant's complete key set, `event` tag included.
 *
 * `serde(tag = "event")` makes the wire form flat, so the tag is a key like any
 * other and the variant set is closed.
 */
export const EVENT_FIELDS: Readonly<Record<string, readonly string[]>> = {
  install_or_upgrade: ["event", "kind", "previous_version"],
  session_start: ["event", "source"],
  session_end: [
    "event",
    "duration_bucket",
    "exit_class",
    "cold_start_bucket",
    "providers",
    "counters",
    "errors",
    "turn_wall",
  ],
  panic: ["event", "site"],
  product_usage: ["event", "counters"],
  model_usage: ["event", "provider", "model", "counters", "turn_wall"],
  tool_usage: ["event", "tool", "calls", "errors"],
  operations_summary: ["event", ...OPERATIONS_FIELDS],
  funnel_usage: ["event", "counters"],
};

export const V6_EVENT_FIELDS: Readonly<Record<string, readonly string[]>> = {
  ...EVENT_FIELDS,
  session_start: ["event", "source", "install_age"],
  model_usage: ["event", "provider", "model", "counters", "turn_wall", "context"],
};

/** Every event discriminant, for the doc-match test. */
export const EVENT_NAMES = Object.keys(EVENT_FIELDS);

// -------------------------------------------------------------------- matchers

/** RFC3339 UTC at second precision — exactly `to_rfc3339_opts(Secs, true)`. */
const SENT_AT_RE = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$/;

/**
 * A canonical lowercase v4 UUID.
 *
 * `docs/TELEMETRY.md` and `envelope.rs` both say v4, and `Uuid::new_v4()` only
 * ever produces this form. The client's own read path accepts any parseable
 * UUID, so this is marginally stricter than the client — deliberately: an
 * `install_id.json` hand-written by something other than Codewhale is exactly
 * the input this endpoint should refuse, and refusing costs the user nothing
 * because the client drops rejected batches silently.
 */
const INSTALL_ID_RE =
  /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;

/** `^\d+\.\d+\.\d+(-[0-9A-Za-z.]+)?$`, plus the inferred length ceiling. */
const VERSION_RE = /^\d+\.\d+\.\d+(-[0-9A-Za-z.]+)?$/;

const LOCAL_VERSION_RE = /^(0|[1-9]\d?)\.(0|[1-9]\d{0,2})\.(0|[1-9]\d{0,2})(-[0-9A-Za-z.]+)?$/;

/** First 12 lowercase hex chars — `envelope::short_hex_sha`. */
const GIT_SHA_RE = /^[0-9a-f]{12}$/;

/** `event::is_reduced_panic_site` — the literal `<dep>`, or a `crates/…` site. */
const PANIC_SITE_RE = /^crates\/[A-Za-z0-9_/.-]+\.rs:\d+:\d+$/;

/**
 * `ProviderKind::as_str()` shape.
 *
 * The client checks the registry before sending. The collector bounds the
 * shape and accepts two additional built-in spellings for v4 and v6 only.
 */
const PROVIDER_RE = /^[a-z0-9]([a-z0-9-]{0,30}[a-z0-9])?$/;

function isProviderId(value: unknown, version: number): value is string {
  return typeof value === "string" && (
    PROVIDER_RE.test(value) ||
    ((version === SCHEMA_VERSION || version === V6_SCHEMA_VERSION) &&
      (value === "siliconflow-CN" || value === "modelstudio-coding-plan-anthropic"))
  );
}

const LOCAL_PROVIDER_RE = /^[A-Za-z0-9]([A-Za-z0-9-]{0,38}[A-Za-z0-9])?$/;

const U32_MAX = 4294967295;

/**
 * `event::is_reported_model_id` shape: a lowercased bundled-catalog id or
 * `other`. The client closes the value against its catalog; the server bounds
 * the shape, as it does for providers.
 */
const MODEL_RE = /^[a-z0-9][a-z0-9._:/@+-]{0,127}$/;

/** Derived contract for CWC's product-only ingress; runtime events stay here. */
export const CWC_PRODUCT_SCHEMA = {
  $schema: "http://json-schema.org/draft-07/schema#",
  $id: "https://codewhale.net/schemas/cwc-product-telemetry-v3.json",
  title: "Codewhale CWC aggregate telemetry v3, notice v5",
  description: "Generated from telemetry-ingest/src/schema.ts; do not edit the JSON artifact. No content or identity fields.",
  type: "object",
  additionalProperties: false,
  required: ENVELOPE_FIELDS,
  properties: {
    schema_version: { const: V3_SCHEMA_VERSION },
    notice_version: { const: V3_NOTICE_VERSION },
    sent_at: { type: "string", pattern: SENT_AT_RE.source },
    install_id: { type: "string", pattern: INSTALL_ID_RE.source },
    app_version: { type: "string", maxLength: MAX_VERSION_LEN, pattern: VERSION_RE.source },
    git_sha: { const: null },
    surface: { enum: SURFACES.filter((surface) => surface === "web-app" || surface === "desktop") },
    os: { const: "other" },
    arch: { const: "other" },
    libc: { const: "none" },
    tty: { const: false },
    events: {
      type: "array",
      minItems: 1,
      maxItems: 1,
      items: {
        type: "object",
        additionalProperties: false,
        required: EVENT_FIELDS.product_usage,
        properties: {
          event: { const: "product_usage" },
          counters: {
            type: "object",
            additionalProperties: false,
            required: PRODUCT_COUNTER_FIELDS,
            properties: Object.fromEntries(PRODUCT_COUNTER_FIELDS.map((field) => [
              field, { type: "integer", minimum: 0, maximum: U32_MAX },
            ])),
          },
        },
      },
    },
  },
} as const;

const aggregateEventSchema = (event: string, fields: readonly string[]) => ({
  type: "object", additionalProperties: false, required: ["event", "counters"],
  properties: {
    event: { const: event },
    counters: {
      type: "object", additionalProperties: false, required: fields,
      properties: Object.fromEntries(fields.map((field) => [field, { type: "integer", minimum: 0, maximum: U32_MAX }])),
    },
  },
});

export const WEBSITE_FUNNEL_SCHEMA = {
  ...CWC_PRODUCT_SCHEMA,
  $id: "https://codewhale.net/schemas/website-funnel-telemetry-v5.json",
  title: "Codewhale website aggregate telemetry v5, notice v7",
  properties: {
    ...CWC_PRODUCT_SCHEMA.properties,
    schema_version: { const: FUNNEL_SCHEMA_VERSION },
    notice_version: { const: FUNNEL_NOTICE_VERSION },
    surface: { const: "website" },
    events: {
      type: "array", minItems: 1, maxItems: BATCH_MAX_EVENTS,
      items: { oneOf: [aggregateEventSchema("product_usage", PRODUCT_COUNTER_FIELDS), aggregateEventSchema("funnel_usage", FUNNEL_COUNTER_FIELDS)] },
    },
  },
} as const;

// ------------------------------------------------------------------ validation

export type RejectKind = "schema_version" | "envelope" | "event";

/**
 * A rejection carries a reason for the tests and a closed kind for the ingest
 * health count. The reason is never sent to a client and never stored.
 */
export type Rejection = { ok: false; kind: RejectKind; reason: string };

/** A batch that satisfies every published rule. */
export type Accepted = { ok: true; batch: Batch };

export type Counters = Record<(typeof COUNTER_FIELDS)[number], number>;
export type Errors = Record<(typeof ERROR_FIELDS)[number], number>;
export type TurnWall = Record<(typeof TURN_WALL_FIELDS)[number], number>;

export type ProductCounters = Record<(typeof PRODUCT_COUNTER_FIELDS)[number], number>;

export type FunnelCounters = Record<(typeof FUNNEL_COUNTER_FIELDS)[number], number>;

type PickerCounters = Record<(typeof PICKER_COUNTER_FIELDS)[number], number>;

export type RunClass = (typeof RUN_CLASSES)[number];

export type LocalEvent =
  | {
      event: "activity_day";
      scope: (typeof SCOPES)[number];
      level: (typeof LEVELS)[number];
      run_class: RunClass;
      days_ago: number;
      gap_days: number | null;
      age_days: number;
    }
  | {
      event: "activation";
      stage: (typeof STAGES)[number];
      run_class: RunClass;
      days_ago: number;
      elapsed: (typeof ELAPSED)[number];
      failed_before: (typeof FAILED_BEFORE)[number];
    }
  | {
      event: "feature_day";
      run_class: RunClass;
      days_ago: number;
      features: Partial<Record<(typeof FEATURES)[number], (typeof FEATURE_STAGES)[number]>>;
    }
  | {
      event: "outcome_usage";
      run_class: RunClass;
      counters: Record<(typeof OUTCOME_COUNTER_FIELDS)[number], number>;
    }
  | {
      event: "model_outcome";
      provider: string;
      model: string;
      counters: Record<(typeof MODEL_OUTCOME_COUNTER_FIELDS)[number], number>;
    }
  | { event: "provider_picker_usage"; counters: PickerCounters }
  | { event: "shell_usage"; counters: Record<(typeof SHELL_COUNTER_FIELDS)[number], number> }
  | {
      event: "feedback_response";
      prompt: (typeof PROMPTS)[number];
      answer: (typeof ANSWERS)[number];
      reason: (typeof REASONS)[number] | null;
    }
  | { event: "client_health"; counters: Record<(typeof HEALTH_COUNTER_FIELDS)[number], number> };

export type Event =
  | LocalEvent
  | { event: "install_or_upgrade"; kind: string; previous_version: string | null }
  | { event: "session_start"; source: string; install_age?: string | null }
  | {
      event: "session_end";
      duration_bucket: string;
      exit_class: string;
      cold_start_bucket: string | null;
      providers: string[];
      counters: Counters;
      errors: Errors;
      turn_wall: TurnWall;
    }
  | { event: "panic"; site: string }
  | { event: "product_usage"; counters: ProductCounters }
  | { event: "funnel_usage"; counters: FunnelCounters }
  | {
      event: "model_usage";
      provider: string;
      model: string;
      counters: Record<(typeof MODEL_COUNTER_FIELDS)[number], number> &
        Partial<Record<(typeof MODEL_COUNTER_FIELDS_V6_EXTRA)[number], number>>;
      turn_wall: TurnWall;
      context?: Record<(typeof CONTEXT_FIELDS)[number], number>;
    }
  | { event: "tool_usage"; tool: string; calls: number; errors: number }
  | ({ event: "operations_summary" } & Record<(typeof OPERATIONS_FIELDS)[number], number>);

export interface Batch {
  schema_version: number;
  consent_version?: number;
  notice_version?: number;
  sent_at: string;
  install_id: string;
  app_version: string;
  git_sha: string | null;
  surface: string;
  os: string;
  arch: string;
  libc: string;
  tty: boolean;
  events: Event[];
}

export type LocalBatch = Batch & {
  schema_version: typeof LOCAL_SCHEMA_VERSION;
  notice_version: typeof LOCAL_NOTICE_VERSION;
  events: LocalEvent[];
};

export function isLocalBatch(batch: Batch): batch is LocalBatch {
  return batch.schema_version === LOCAL_SCHEMA_VERSION;
}

export function knownSchemaVersion(value: unknown): number | null {
  if (!isPlainObject(value)) return null;
  const version = value.schema_version;
  return (KNOWN_SCHEMA_VERSIONS as readonly unknown[]).includes(version) ? (version as number) : null;
}

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return (
    typeof value === "object" && value !== null && !Array.isArray(value)
  );
}

/** Exact key-set equality. Missing keys and extra keys are both fatal. */
function keysExactly(
  value: Record<string, unknown>,
  expected: readonly string[],
  where: string,
): string | null {
  const actual = Object.keys(value);
  if (actual.length !== expected.length) {
    const extra = actual.filter((key) => !expected.includes(key));
    if (extra.length > 0) return `${where}: unexpected key ${extra[0]}`;
    const missing = expected.filter((key) => !actual.includes(key));
    return `${where}: missing key ${missing[0]}`;
  }
  for (const key of actual) {
    if (!expected.includes(key)) return `${where}: unexpected key ${key}`;
  }
  return null;
}

function enumString(
  value: unknown,
  allowed: readonly string[],
  where: string,
): string | null {
  if (typeof value !== "string" || !allowed.includes(value)) {
    return `${where}: not one of the documented values`;
  }
  return null;
}

function countMap(
  value: unknown,
  fields: readonly string[],
  where: string,
  max: number,
): string | null {
  if (!isPlainObject(value)) return `${where}: not an object`;
  const keyError = keysExactly(value, fields, where);
  if (keyError) return keyError;
  for (const field of fields) {
    const item = value[field];
    if (typeof item !== "number" || !Number.isInteger(item) || item < 0 || item > max) {
      return `${where}.${field}: not a count`;
    }
  }
  return null;
}

function u32Map(
  value: unknown,
  fields: readonly string[],
  where: string,
): string | null {
  if (!isPlainObject(value)) return `${where}: not an object`;
  const keyError = keysExactly(value, fields, where);
  if (keyError) return keyError;
  for (const field of fields) {
    const item = value[field];
    if (
      typeof item !== "number" ||
      !Number.isInteger(item) ||
      item < 0 ||
      item > U32_MAX
    ) {
      return `${where}.${field}: not a u32`;
    }
  }
  return null;
}

function u32Fields(
  value: Record<string, unknown>,
  fields: readonly string[],
  where: string,
): string | null {
  for (const field of fields) {
    const item = value[field];
    if (typeof item !== "number" || !Number.isInteger(item) || item < 0 || item > U32_MAX) {
      return `${where}.${field}: not a u32`;
    }
  }
  return null;
}

function validateEvent(value: unknown, where: string, version: number): string | null {
  const v6 = version === V6_SCHEMA_VERSION;
  if (!isPlainObject(value)) return `${where}: not an object`;
  const name = value.event;
  const eventFields = v6 ? V6_EVENT_FIELDS : EVENT_FIELDS;
  if (typeof name !== "string" || !Object.hasOwn(eventFields, name)) {
    return `${where}: unknown event discriminant`;
  }
  const keyError = keysExactly(value, eventFields[name], `${where}(${name})`);
  if (keyError) return keyError;

  switch (name) {
    case "install_or_upgrade": {
      const kindError = enumString(
        value.kind,
        INSTALL_KINDS,
        `${where}.kind`,
      );
      if (kindError) return kindError;
      const previous = value.previous_version;
      if (previous !== null) {
        if (
          typeof previous !== "string" ||
          previous.length > MAX_VERSION_LEN ||
          !VERSION_RE.test(previous)
        ) {
          return `${where}.previous_version: not a release version string`;
        }
      }
      return null;
    }
    case "session_start": {
      const sourceError = enumString(
        value.source,
        v6 ? V6_SESSION_SOURCES : SESSION_SOURCES,
        `${where}.source`,
      );
      if (sourceError || !v6 || value.install_age === null) return sourceError;
      return enumString(value.install_age, INSTALL_AGES, `${where}.install_age`);
    }
    case "session_end": {
      const bucketError = enumString(
        value.duration_bucket,
        DURATION_BUCKETS,
        `${where}.duration_bucket`,
      );
      if (bucketError) return bucketError;
      const exitError = enumString(
        value.exit_class,
        v6 ? V6_EXIT_CLASSES : EXIT_CLASSES,
        `${where}.exit_class`,
      );
      if (exitError) return exitError;
      if (value.cold_start_bucket !== null) {
        const coldError = enumString(
          value.cold_start_bucket,
          COLD_START_BUCKETS,
          `${where}.cold_start_bucket`,
        );
        if (coldError) return coldError;
      }
      const providers = value.providers;
      if (!Array.isArray(providers)) return `${where}.providers: not an array`;
      if (providers.length > MAX_PROVIDERS) {
        return `${where}.providers: too many entries`;
      }
      let previous: string | null = null;
      for (const provider of providers) {
        if (!isProviderId(provider, version)) {
          return `${where}.providers: not a provider id`;
        }
        // The doc says "sorted, deduplicated". A client that started shipping
        // the customer's own `[providers.<name>]` table key would land here
        // first, because an unsorted or repeated list is the cheapest signal
        // that this array stopped coming from `ProviderKind::as_str()`.
        if (previous !== null && provider <= previous) {
          return `${where}.providers: not sorted and deduplicated`;
        }
        previous = provider;
      }
      return (
        u32Map(value.counters, COUNTER_FIELDS, `${where}.counters`) ??
        u32Map(value.errors, ERROR_FIELDS, `${where}.errors`) ??
        u32Map(value.turn_wall, TURN_WALL_FIELDS, `${where}.turn_wall`)
      );
    }
    case "operations_summary": {
      const { event: _event, ...counts } = value;
      return u32Map(counts, OPERATIONS_FIELDS, where);
    }
    case "product_usage":
      return u32Map(value.counters, PRODUCT_COUNTER_FIELDS, `${where}.counters`);
    case "funnel_usage":
      return u32Map(value.counters, FUNNEL_COUNTER_FIELDS, `${where}.counters`);
    case "model_usage": {
      if (!isProviderId(value.provider, version)) {
        return `${where}.provider: not a provider id`;
      }
      if (typeof value.model !== "string" || !MODEL_RE.test(value.model)) {
        return `${where}.model: not a catalogued model id`;
      }
      const counterError = v6
        ? countMap(value.counters, V6_MODEL_COUNTER_FIELDS, `${where}.counters`, Number.MAX_SAFE_INTEGER) ??
          u32Fields(value.counters as Record<string, unknown>, ["requests", "generation_secs"], `${where}.counters`)
        : countMap(value.counters, MODEL_COUNTER_FIELDS, `${where}.counters`, Number.MAX_SAFE_INTEGER);
      return (
        counterError ??
        u32Map(value.turn_wall, TURN_WALL_FIELDS, `${where}.turn_wall`) ??
        (v6 ? u32Map(value.context, CONTEXT_FIELDS, `${where}.context`) : null)
      );
    }
    case "tool_usage":
      return (
        enumString(value.tool, TOOL_NAMES, `${where}.tool`) ??
        countMap({ calls: value.calls, errors: value.errors }, ["calls", "errors"], where, U32_MAX)
      );
    case "panic": {
      const site = value.site;
      if (typeof site !== "string" || site.length > MAX_PANIC_SITE_LEN) {
        return `${where}.site: not a string`;
      }
      if (site !== "<dep>" && !PANIC_SITE_RE.test(site)) {
        return `${where}.site: not a reduced panic site`;
      }
      return null;
    }
    default:
      return `${where}: unknown event discriminant`;
  }
}

function boundedInt(value: unknown, min: number, max: number): value is number {
  return typeof value === "number" && Number.isInteger(value) && value >= min && value <= max;
}

function validateLocalEvent(value: unknown, where: string, surface: unknown): string | null {
  if (!isPlainObject(value)) return `${where}: not an object`;
  const name = value.event;
  if (typeof name !== "string" || !Object.hasOwn(LOCAL_EVENT_FIELDS, name)) {
    return `${where}: unknown event discriminant`;
  }
  const keyError = keysExactly(value, LOCAL_EVENT_FIELDS[name], `${where}(${name})`);
  if (keyError) return keyError;

  switch (name) {
    case "activity_day": {
      const enumError =
        enumString(value.scope, SCOPES, `${where}.scope`) ??
        enumString(value.level, LEVELS, `${where}.level`) ??
        enumString(value.run_class, RUN_CLASSES, `${where}.run_class`);
      if (enumError) return enumError;
      if (!boundedInt(value.days_ago, 0, MAX_DAYS_AGO)) return `${where}.days_ago: out of range`;
      if (!boundedInt(value.age_days, 0, MAX_AGE_DAYS)) return `${where}.age_days: out of range`;
      if (value.gap_days !== null && !boundedInt(value.gap_days, 1, MAX_GAP_DAYS)) {
        return `${where}.gap_days: out of range`;
      }
      if ((value.gap_days === null) !== (value.age_days === 0)) {
        return `${where}: age_days is 0 exactly when gap_days is null`;
      }
      return value.gap_days === null || value.gap_days <= value.age_days
        ? null
        : `${where}: gap_days is never greater than age_days`;
    }
    case "activation": {
      const enumError =
        enumString(value.stage, STAGES, `${where}.stage`) ??
        enumString(value.run_class, RUN_CLASSES, `${where}.run_class`) ??
        enumString(value.elapsed, ELAPSED, `${where}.elapsed`) ??
        enumString(value.failed_before, FAILED_BEFORE, `${where}.failed_before`);
      if (enumError) return enumError;
      if (!boundedInt(value.days_ago, 0, MAX_DAYS_AGO)) return `${where}.days_ago: out of range`;
      if (value.stage === "first_launch" && value.elapsed !== "lt_5m") {
        return `${where}.elapsed: first_launch reports lt_5m`;
      }
      if (value.stage !== "first_turn_ok" && value.failed_before !== "0") {
        return `${where}.failed_before: only first_turn_ok counts failures`;
      }
      return null;
    }
    case "feature_day": {
      const classError = enumString(value.run_class, RUN_CLASSES, `${where}.run_class`);
      if (classError) return classError;
      if (!boundedInt(value.days_ago, 0, MAX_DAYS_AGO)) return `${where}.days_ago: out of range`;
      const features = value.features;
      if (!isPlainObject(features)) return `${where}.features: not an object`;
      const names = Object.keys(features);
      if (names.length === 0) return `${where}.features: empty`;
      for (const feature of names) {
        const featureError =
          enumString(feature, FEATURES, `${where}.features`) ??
          enumString(features[feature], FEATURE_STAGES, `${where}.features.${feature}`);
        if (featureError) return featureError;
      }
      return null;
    }
    case "outcome_usage":
      return (
        enumString(value.run_class, RUN_CLASSES, `${where}.run_class`) ??
        countMap(value.counters, OUTCOME_COUNTER_FIELDS, `${where}.counters`, LOCAL_MAX_COUNTER)
      );
    case "model_outcome":
      if (typeof value.provider !== "string" || !LOCAL_PROVIDER_RE.test(value.provider)) {
        return `${where}.provider: not a provider id`;
      }
      if (typeof value.model !== "string" || !MODEL_RE.test(value.model)) {
        return `${where}.model: not a catalogued model id`;
      }
      return countMap(value.counters, MODEL_OUTCOME_COUNTER_FIELDS, `${where}.counters`, LOCAL_MAX_COUNTER);
    case "provider_picker_usage": {
      const surfaceError = enumString(surface, PICKER_SURFACES, `${where}: surface`);
      if (surfaceError) return surfaceError;
      const error = countMap(value.counters, PICKER_COUNTER_FIELDS, `${where}.counters`, MAX_PICKER_OPENS);
      if (error) return error;
      const { opens, selections } = value.counters as PickerCounters;
      return opens > 0 && selections <= opens ? null : `${where}.counters: inconsistent picker totals`;
    }
    case "shell_usage":
      return (
        enumString(surface, SHELL_SURFACES, `${where}: surface`) ??
        countMap(value.counters, SHELL_COUNTER_FIELDS, `${where}.counters`, LOCAL_MAX_COUNTER)
      );
    case "feedback_response": {
      const enumError =
        enumString(value.prompt, PROMPTS, `${where}.prompt`) ??
        enumString(value.answer, ANSWERS, `${where}.answer`);
      if (enumError) return enumError;
      if (value.reason === null) return null;
      if (value.answer !== "no") return `${where}.reason: only a no answer carries a reason`;
      return enumString(value.reason, REASONS, `${where}.reason`);
    }
    case "client_health":
      return countMap(value.counters, HEALTH_COUNTER_FIELDS, `${where}.counters`, LOCAL_MAX_COUNTER);
    default:
      return `${where}: unknown event discriminant`;
  }
}

function localFactKey(event: Record<string, unknown>): string | null {
  switch (event.event) {
    case "activity_day":
      return JSON.stringify(["activity_day", event.scope, event.level, event.run_class, event.days_ago]);
    case "activation":
      return JSON.stringify(["activation", event.stage, event.run_class]);
    case "feature_day":
      return JSON.stringify(["feature_day", event.run_class, event.days_ago]);
    case "model_outcome":
      return JSON.stringify(["model_outcome", event.provider, event.model]);
    default:
      return null;
  }
}

function validateLocalEvents(events: unknown[], surface: unknown): string | null {
  if (events.length < LOCAL_MIN_EVENTS || events.length > LOCAL_MAX_EVENTS) {
    return "events: schema v7 carries 1 to 32 events";
  }
  const seen = new Map<string, number>();
  const facts = new Set<string>();
  for (let index = 0; index < events.length; index += 1) {
    const event = events[index];
    const eventError = validateLocalEvent(event, `events[${index}]`, surface);
    if (eventError) return eventError;
    const name = (event as { event: string }).event;
    const fact = localFactKey(event as Record<string, unknown>);
    if (fact !== null) {
      if (facts.has(fact)) return `events: the same ${name} fact appears twice`;
      facts.add(fact);
    }
    const count = (seen.get(name) ?? 0) + 1;
    seen.set(name, count);
    if ((LOCAL_SINGLETON_EVENTS as readonly string[]).includes(name) && count > 1) {
      return `events: at most one ${name} per batch`;
    }
    if (name === "model_outcome" && count > MAX_MODEL_OUTCOMES) {
      return "events: too many model_outcome events";
    }
    if (name === "feedback_response" && count > MAX_FEEDBACK_RESPONSES) {
      return "events: too many feedback_response events";
    }
  }
  return null;
}

function reject(kind: RejectKind, reason: string): Rejection {
  return { ok: false, kind, reason };
}

/**
 * Validate one decoded batch against the published schema.
 *
 * Returns the batch on success. On failure the reason is for tests and local
 * reasoning only — the handler answers with a bare status and no body, because
 * echoing a parse error back is a way to learn what the endpoint stores.
 */
export function validateBatch(value: unknown): Accepted | Rejection {
  if (!isPlainObject(value)) return reject("envelope", "batch: not an object");

  const version = value.schema_version;
  const legacy = version === 1;
  const explicitConsent = version === 2;
  const v3 = version === V3_SCHEMA_VERSION;
  const v4 = version === SCHEMA_VERSION;
  const funnel = version === FUNNEL_SCHEMA_VERSION;
  const v6 = version === V6_SCHEMA_VERSION;
  const local = version === LOCAL_SCHEMA_VERSION;
  const preUsage = legacy || explicitConsent || v3;
  if (!preUsage && !v4 && !funnel && !v6 && !local) {
    return reject("schema_version", "batch.schema_version: unsupported");
  }
  const fields = legacy ? LEGACY_ENVELOPE_FIELDS : explicitConsent ? V2_ENVELOPE_FIELDS : ENVELOPE_FIELDS;
  const keyError = keysExactly(value, fields, "batch");
  if (keyError) return reject("envelope", keyError);
  if (explicitConsent && value.consent_version !== CONSENT_VERSION) {
    return reject("envelope", "batch.consent_version: explicit current consent required");
  }
  const requiredNotice = local ? LOCAL_NOTICE_VERSION
    : v6 ? V6_NOTICE_VERSION
    : funnel ? FUNNEL_NOTICE_VERSION
    : v3 ? V3_NOTICE_VERSION
    : NOTICE_VERSION;
  if (!legacy && !explicitConsent && value.notice_version !== requiredNotice) {
    return reject("envelope", "batch.notice_version: current policy required");
  }
  if (typeof value.sent_at !== "string" || !SENT_AT_RE.test(value.sent_at)) {
    return reject("envelope", "batch.sent_at: not RFC3339 UTC seconds");
  }
  if (
    typeof value.install_id !== "string" ||
    !INSTALL_ID_RE.test(value.install_id)
  ) {
    return reject("envelope", "batch.install_id: not a v4 uuid");
  }
  if (
    typeof value.app_version !== "string" ||
    value.app_version.length > MAX_VERSION_LEN ||
    !VERSION_RE.test(value.app_version)
  ) {
    return reject("envelope", "batch.app_version: not a release version");
  }
  if (local && !LOCAL_VERSION_RE.test(value.app_version)) {
    return reject("envelope", "batch.app_version: outside the schema v7 version bounds");
  }
  if (value.git_sha !== null) {
    if (typeof value.git_sha !== "string" || !GIT_SHA_RE.test(value.git_sha)) {
      return reject("envelope", "batch.git_sha: not 12 hex chars or null");
    }
  }
  if ((funnel || local) && (
    value.git_sha !== null || value.arch !== "other" || value.libc !== "none" || value.tty !== false
  )) {
    return reject("envelope", "batch: aggregate requires a no-fingerprint envelope");
  }
  if (funnel && value.os !== "other") {
    return reject("envelope", "batch: aggregate requires a no-fingerprint envelope");
  }
  const surfaces = local ? LOCAL_SURFACES : funnel ? ["website"] : legacy ? LEGACY_SURFACES : SURFACES;
  const enumErrors =
    enumString(value.surface, surfaces, "batch.surface") ??
    enumString(value.os, OSES, "batch.os") ??
    enumString(value.arch, ARCHES, "batch.arch") ??
    enumString(value.libc, LIBCS, "batch.libc");
  if (enumErrors) return reject("envelope", enumErrors);

  if (typeof value.tty !== "boolean") {
    return reject("envelope", "batch.tty: not a boolean");
  }
  if (!Array.isArray(value.events)) {
    return reject("envelope", "batch.events: not an array");
  }
  if (value.events.length > BATCH_MAX_EVENTS) {
    return reject("envelope", "batch.events: over BATCH_MAX_EVENTS");
  }
  if (local) {
    const localError = validateLocalEvents(value.events, value.surface);
    if (localError) return reject("event", localError);
    return { ok: true, batch: value as unknown as Batch };
  }
  if (funnel && value.events.length === 0) return reject("event", "events: schema v5 requires an aggregate");
  for (let index = 0; index < value.events.length; index += 1) {
    const event = value.events[index];
    if (isPlainObject(event)) {
      if (typeof event.event === "string" && Object.hasOwn(LOCAL_EVENT_FIELDS, event.event)) {
        return reject("event", "events: local aggregate events require schema v7");
      }
      if (funnel && event.event !== "funnel_usage" && event.event !== "product_usage") {
        return reject("event", "events: schema v5 website accepts aggregate product/funnel events only");
      }
      if (event.event === "funnel_usage" && (!funnel || value.surface !== "website")) {
        return reject("event", "events: funnel_usage requires schema v5 website");
      }
      if (legacy && (event.event === "product_usage" || event.event === "operations_summary")) {
        return reject("event", "events: aggregate product/operations events require schema v2 or v3");
      }
      if (preUsage && (event.event === "model_usage" || event.event === "tool_usage")) {
        return reject("event", "events: model_usage and tool_usage require schema v4 or later");
      }
      if (preUsage && event.event === "session_start" && event.source === "ci") {
        return reject("event", "events: the ci session source requires schema v4");
      }
      if (event.event === "operations_summary" && value.surface !== "control-plane") {
        return reject("event", "events: operations_summary requires control-plane surface");
      }
    }
    const eventError = validateEvent(event, `events[${index}]`, version);
    if (eventError) return reject("event", eventError);
  }

  return { ok: true, batch: value as unknown as Batch };
}
