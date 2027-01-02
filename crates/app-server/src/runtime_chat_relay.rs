//! Isolated native Runtime execution for account-owned Chat relay commands.
//!
//! The managed control plane supplies only opaque tenant/thread/turn bindings
//! and an exact non-secret provider route. Provider credentials and local
//! paths stay inside the Runtime. Every Chat thread is a dedicated
//! [`RuntimeThreadManager`] thread with an empty model-visible tool allowlist;
//! the active interactive TUI thread is never reused.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use codewhale_plugins::PluginRegistry;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use codewhale_engine::{
    core::engine::ISOLATED_CHAT_SYSTEM_PROMPT,
    runtime_threads::{
        RuntimeTurnStatus, manager::CreateThreadRequest, manager::RuntimeThreadManager,
        manager::RuntimeThreadManagerConfig, manager::StartTurnRequest,
    },
};
use codewhale_runtime::config::{Config, MemoryBackend, MemoryConfig, SkillsConfig};

#[cfg(test)]
use codewhale_engine::runtime_threads::RuntimeEventRecord;
#[cfg(test)]
use codewhale_runtime::config::ContextConfig;

const STATE_SCHEMA_VERSION: u32 = 2;
const MAX_RELAY_ID_BYTES: usize = 240;
const MAX_OPERATION_KEY_BYTES: usize = 128;
const STATE_FILE: &str = "runtime-chat-bindings.json";
const SCOPE_LOCK_FILE: &str = "runtime-chat.owner.lock";
const RELAY_OFFSET_SCAN_LIMIT: usize = 512;
const RELAY_DELTA_COALESCE_BYTE_CAP: usize = 32 * 1024;
const RELAY_MAX_PROJECTION_ENVELOPE_BYTES: usize = 128 * 1024;
const RELAY_ENVELOPE_OVERHEAD_BYTES: usize = 512;

pub(crate) struct RelayJournalUsage {
    counts: Mutex<(usize, usize, u64)>,
}

impl Default for RelayJournalUsage {
    fn default() -> Self {
        Self {
            counts: Mutex::new((0, 0, 1)),
        }
    }
}

impl RelayJournalUsage {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn store(&self, events: usize, bytes: usize, next_seq: u64) {
        *self.counts.lock() = (events, bytes, next_seq.max(1));
    }

    pub(crate) fn snapshot(&self) -> (usize, usize, u64) {
        *self.counts.lock()
    }
}

mod framing;
use framing::{
    ProjectionDecision, bind_owner_scope, canonical_json_value, clamp_delta_projection,
    encoded_projection_wire_bytes, estimated_projection_bytes, hex_digest, owner_scope_fingerprint,
    project_native_event, projection_is_integrity_critical, reserved_native_turn_id,
    resolve_interrupt_target, scoped_private_dir, source_event_id, validate_existing_binding,
    validate_owner_component,
};
pub(crate) use framing::{
    RelayJournalBudget, clamp_runtime_chat_envelope, coalesce_delta_envelope,
};

#[derive(Debug, Clone)]
struct ClaimedProjectionBatch {
    covered_seqs: Vec<u64>,
    estimated_bytes: usize,
    end_offset: Option<u64>,
    offset_epoch: u64,
}

#[derive(Debug, Clone, Copy, Default)]
struct ThreadReadCursor {
    offset: u64,
    epoch: u64,
}

#[cfg(test)]
static TEST_STATE_PERSIST_FAILURES: std::sync::Mutex<Vec<(PathBuf, usize)>> =
    std::sync::Mutex::new(Vec::new());

#[cfg(test)]
fn inject_state_persist_failures(path: &Path, count: usize) {
    assert!(count > 0);
    TEST_STATE_PERSIST_FAILURES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push((path.to_path_buf(), count));
}

#[cfg(test)]
fn take_state_persist_failure(path: &Path) -> bool {
    let mut failures = TEST_STATE_PERSIST_FAILURES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(index) = failures.iter().position(|(target, _)| target == path) else {
        return false;
    };
    if failures[index].1 > 1 {
        failures[index].1 -= 1;
    } else {
        failures.remove(index);
    }
    true
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuntimeChatPrompt {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structured_review: Option<codewhale_protocol::op::ReviewOperation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_model_owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_constitution:
        Option<codewhale_config::user_constitution::ProfileConstitutionSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<std::num::NonZeroU32>,
    #[serde(rename = "type")]
    pub command_type: String,
    pub run_id: String,
    pub turn_id: String,
    pub operation_key: String,
    pub runtime_binding_id: String,
    pub runtime_thread_id: String,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<codewhale_app_server_protocol::runtime::RuntimeImageInput>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
    pub model: String,
    pub model_provider: String,
    pub model_provider_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    pub allowed_tools: Vec<String>,
    pub mode: String,
    pub requested_mode: String,
    pub workspace: RuntimeChatWorkspace,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuntimeChatWorkspace {
    pub id: String,
    pub target_ref: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeChatControlScope {
    pub(crate) runtime_binding_id: String,
    pub(crate) runtime_thread_id: String,
}

#[derive(Debug, Clone)]
pub struct RuntimeChatProjection {
    pub run_id: String,
    pub native_thread_id: String,
    pub native_seq: u64,
    pub source_event_id: String,
    pub virtual_thread_id: String,
    pub virtual_turn_id: String,
    pub event: &'static str,
    pub timestamp: String,
    pub payload: Value,
    pub claim_generation: u64,
}

#[derive(Clone)]
pub(crate) struct RuntimeChatRelayHost {
    manager: Arc<RuntimeThreadManager>,
    config: Arc<Config>,
    state: Arc<Mutex<RelayState>>,
    state_path: Arc<PathBuf>,
    target_ref: Arc<String>,
    session_id: Arc<String>,
    _scope_lock: Arc<RelayScopeLock>,
    apply_lock: Arc<tokio::sync::Mutex<()>>,
    inference_ownership:
        Arc<Mutex<Option<codewhale_engine::client::RuntimeChatInferenceOwnership>>>,
    claimed_projections: Arc<Mutex<HashSet<(String, u64)>>>,
    claimed_batches: Arc<Mutex<HashMap<(String, u64), ClaimedProjectionBatch>>>,
    claim_epoch: Arc<AtomicU64>,
    next_claim_generation: Arc<AtomicU64>,
    min_valid_claim_generation: Arc<Mutex<HashMap<String, u64>>>,
    read_offsets: Arc<Mutex<HashMap<String, ThreadReadCursor>>>,
    journaled_source_ids: Arc<Mutex<HashSet<String>>>,
    journaled_sources_generation: Arc<AtomicU64>,
    reconciled_sources_generation: Arc<Mutex<HashMap<String, u64>>>,
    recovery_scan_offsets: Arc<Mutex<HashMap<String, (u64, u64)>>>,
    pending_cursor_repairs: Arc<Mutex<HashMap<String, PendingCursorRepair>>>,
    blocked_restored_sources: Arc<Mutex<HashSet<String>>>,
    acked_cursors: Arc<Mutex<HashMap<String, u64>>>,
    cursor_repaired_signal: Arc<AtomicBool>,
    blocked_capacity_waits: Arc<Mutex<HashMap<String, (usize, bool)>>>,
    scan_binding_cursor: Arc<std::sync::atomic::AtomicUsize>,
    authorized_run_id: Arc<Mutex<Option<String>>>,
}

#[derive(Debug, Clone)]
struct PendingCursorRepair {
    native_thread_id: String,
    native_seq: u64,
    completed_turns: Vec<(u64, String)>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RelayState {
    schema_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    owner_scope_fingerprint: Option<String>,
    #[serde(default)]
    bindings: Vec<RelayThreadBinding>,
}

impl Default for RelayState {
    fn default() -> Self {
        Self {
            schema_version: STATE_SCHEMA_VERSION,
            owner_scope_fingerprint: None,
            bindings: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RelayThreadBinding {
    run_id: String,
    runtime_binding_id: String,
    virtual_thread_id: String,
    native_thread_id: String,
    model: String,
    model_provider: String,
    model_provider_id: String,
    first_operation_fingerprint: String,
    system_prompt_fingerprint: Option<String>,
    #[serde(default)]
    turns: BTreeMap<String, RelayTurnBinding>,
    #[serde(default)]
    projected_native_seq: u64,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RelayTurnBinding {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    review_request_fingerprint: Option<String>,
    native_turn_id: String,
    operation_fingerprint: String,
    request_fingerprint: String,
    #[serde(default)]
    terminal_projected: bool,
    /// True only when the deterministic reservation was durably written but
    /// native start was proven to have rejected before accepting provider work.
    /// This distinguishes a retryable reservation from an already-projected
    /// terminal turn, whose exact replay must remain settled.
    #[serde(default)]
    start_rejected: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TurnReservationDisposition {
    New,
    Reopened,
    ExistingUnsettled,
    ExistingTerminal,
}

impl RelayState {
    fn validate(&self) -> Result<()> {
        if self.schema_version != STATE_SCHEMA_VERSION {
            bail!("Runtime Chat binding state uses an unsupported schema");
        }
        if let Some(owner) = self.owner_scope_fingerprint.as_deref() {
            validate_fingerprint(owner)?;
        } else if !self.bindings.is_empty() {
            bail!("Runtime Chat binding state has no account owner");
        }
        let mut binding_ids = HashSet::new();
        let mut virtual_threads = HashSet::new();
        let mut native_threads = HashSet::new();
        for binding in &self.bindings {
            validate_relay_id(&binding.run_id, "run id")?;
            validate_relay_id(&binding.runtime_binding_id, "binding id")?;
            validate_virtual_thread_id(&binding.virtual_thread_id)?;
            validate_native_record_id(&binding.native_thread_id, "native thread id")?;
            validate_route_id(&binding.model_provider, "provider id")?;
            validate_route_id(&binding.model_provider_id, "model-provider id")?;
            validate_model_id(&binding.model)?;
            validate_fingerprint(&binding.first_operation_fingerprint)?;
            if let Some(fingerprint) = binding.system_prompt_fingerprint.as_deref() {
                validate_fingerprint(fingerprint)?;
            }
            if !binding_ids.insert(binding.runtime_binding_id.clone())
                || !virtual_threads.insert(binding.virtual_thread_id.clone())
                || !native_threads.insert(binding.native_thread_id.clone())
            {
                bail!("Runtime Chat binding state contains duplicate thread authority");
            }
            for (virtual_turn_id, turn) in &binding.turns {
                validate_virtual_turn_id(virtual_turn_id)?;
                validate_native_record_id(&turn.native_turn_id, "native turn id")?;
                if let Some(fingerprint) = &turn.review_request_fingerprint {
                    validate_fingerprint(fingerprint)?;
                }
                validate_fingerprint(&turn.operation_fingerprint)?;
                validate_fingerprint(&turn.request_fingerprint)?;
            }
        }
        Ok(())
    }
}

impl RuntimeChatRelayHost {
    pub(crate) async fn workspace_restore_guard(
        &self,
        workspace: &Path,
    ) -> Result<tokio::sync::OwnedRwLockWriteGuard<()>, String> {
        self.manager
            .workspace_restore_guard(workspace)
            .await
            .map_err(|error| error.to_string())
    }

    pub(crate) fn open(
        config: Config,
        _plugin_registry: Arc<PluginRegistry>,
        private_root: PathBuf,
        target_ref: String,
        session_id: String,
    ) -> Result<Self, String> {
        validate_owner_component(&target_ref, "target")?;
        validate_owner_component(&session_id, "session")?;
        let private_dir = scoped_private_dir(&private_root, &target_ref, &session_id);
        fs::create_dir_all(&private_dir)
            .map_err(|_| "Runtime Chat could not prepare private local state.".to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&private_dir, fs::Permissions::from_mode(0o700))
                .map_err(|_| "Runtime Chat could not protect private local state.".to_string())?;
        }
        let scope_lock =
            RelayScopeLock::acquire(&private_dir.join(SCOPE_LOCK_FILE)).map_err(|error| {
                // Only WouldBlock is genuine contention. Any other lock
                // failure is a local IO fault, and misreporting it as
                // ownership hides the cause (#5735's flake evidence).
                let contention = error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(codewhale_util::lock::is_contention);
                if contention {
                    "Another Codewhale process already owns this Runtime Chat account session."
                        .to_string()
                } else {
                    format!("Runtime Chat could not take its owner lock: {error:#}")
                }
            })?;
        let state_path = private_dir.join(STATE_FILE);
        let state = load_state(&state_path).map_err(|_| {
            "The saved Runtime Chat binding state could not be trusted.".to_string()
        })?;
        state.validate().map_err(|_| {
            "The saved Runtime Chat binding state could not be trusted.".to_string()
        })?;

        // Reuse the native Runtime thread engine and durable records, but keep
        // account Chat in its own private store and empty workspace. The
        // dedicated system-prompt override below is the model-visible boundary;
        // this workspace/config hardening also prevents local project, memory,
        // instruction, and skill sources from becoming fallback context.
        let (execution_config, chat_workspace) =
            isolated_chat_execution_config(&config, &private_dir)?;
        let relay_plugin_registry = Arc::new(PluginRegistry::empty(&chat_workspace));
        let task_data_dir = private_dir.join("tasks");
        let mut manager_cfg = RuntimeThreadManagerConfig::from_task_data_dir(task_data_dir);
        manager_cfg.data_dir = private_dir.join("runtime");
        let manager = RuntimeThreadManager::open_host(
            execution_config,
            chat_workspace,
            manager_cfg,
            relay_plugin_registry,
            codewhale_engine::core::engine::EngineHostProfile::Headless,
            None,
            None,
        )
        .map_err(|_| "Runtime Chat could not open its isolated native thread store.".to_string())?;

        Ok(Self {
            manager: Arc::new(manager),
            config: Arc::new(config),
            state: Arc::new(Mutex::new(state)),
            state_path: Arc::new(state_path),
            target_ref: Arc::new(target_ref),
            session_id: Arc::new(session_id),
            _scope_lock: Arc::new(scope_lock),
            apply_lock: Arc::new(tokio::sync::Mutex::new(())),
            inference_ownership: Arc::new(Mutex::new(None)),
            claimed_projections: Arc::new(Mutex::new(HashSet::new())),
            claimed_batches: Arc::new(Mutex::new(HashMap::new())),
            claim_epoch: Arc::new(AtomicU64::new(0)),
            next_claim_generation: Arc::new(AtomicU64::new(1)),
            min_valid_claim_generation: Arc::new(Mutex::new(HashMap::new())),
            read_offsets: Arc::new(Mutex::new(HashMap::new())),
            journaled_source_ids: Arc::new(Mutex::new(HashSet::new())),
            journaled_sources_generation: Arc::new(AtomicU64::new(0)),
            reconciled_sources_generation: Arc::new(Mutex::new(HashMap::new())),
            recovery_scan_offsets: Arc::new(Mutex::new(HashMap::new())),
            pending_cursor_repairs: Arc::new(Mutex::new(HashMap::new())),
            blocked_restored_sources: Arc::new(Mutex::new(HashSet::new())),
            acked_cursors: Arc::new(Mutex::new(HashMap::new())),
            cursor_repaired_signal: Arc::new(AtomicBool::new(false)),
            blocked_capacity_waits: Arc::new(Mutex::new(HashMap::new())),
            scan_binding_cursor: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            authorized_run_id: Arc::new(Mutex::new(None)),
        })
    }

    pub(crate) fn catalog(&self, challenge: &str) -> Result<Value, String> {
        self.ensure_account_bound()?;
        crate::runtime_api::runtime_chat_relay_catalog(&self.config, challenge)
    }

    pub(crate) fn catalog_payload_fingerprint(payload: &Value) -> Result<String, String> {
        serde_json::to_vec(&canonical_json_value(payload))
            .map(|bytes| hex_digest(Sha256::digest(bytes)))
            .map_err(|_| "Runtime Chat could not fingerprint its safe catalog.".to_string())
    }

    pub(crate) fn bind_account(&self, account_ref: &str, target_ref: &str) -> Result<(), String> {
        validate_owner_component(account_ref, "account")?;
        if target_ref != self.target_ref.as_str() {
            return Err("The Runtime Chat account owner does not match this target.".to_string());
        }
        let owner = owner_scope_fingerprint(account_ref, target_ref, &self.session_id);
        self.persist_state_update_blocking(
            "Runtime Chat could not persist its account ownership.",
            |state| bind_owner_scope(state, &owner),
        )
    }

    pub(crate) fn authorize_run(&self, run_id: &str) -> Result<(), String> {
        validate_relay_id(run_id, "run id")
            .map_err(|_| "The Runtime Chat attachment has an invalid run identity.".to_string())?;
        self.ensure_account_bound()?;
        let mut durable_other_run_is_unsettled = self.state.lock().bindings.iter().any(|binding| {
            binding.run_id != run_id && binding.turns.values().any(|turn| !turn.terminal_projected)
        });
        if durable_other_run_is_unsettled && !self.journaled_source_ids.lock().is_empty() {
            self.reconcile_other_run_journaled_terminals(run_id);
            durable_other_run_is_unsettled = self.state.lock().bindings.iter().any(|binding| {
                binding.run_id != run_id
                    && binding.turns.values().any(|turn| !turn.terminal_projected)
            });
        }
        if durable_other_run_is_unsettled {
            return Err(
                "Finish or interrupt the active Runtime Chat turn before attaching another run."
                    .to_string(),
            );
        }
        if self.has_any_unsettled_turns() && self.inference_ownership.lock().is_none() {
            let ownership =
                codewhale_engine::client::try_acquire_runtime_chat_inference_ownership()
                    .ok_or_else(|| {
                        "Finish the active local turn before recovering Runtime Chat.".to_string()
                    })?;
            *self.inference_ownership.lock() = Some(ownership);
        }
        *self.authorized_run_id.lock() = Some(run_id.to_string());
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn has_unsettled_authorized_turns(&self) -> bool {
        self.authorized_run_id
            .lock()
            .as_deref()
            .is_some_and(|run_id| self.has_unsettled_turns_for_run(run_id))
    }

    pub(crate) fn has_any_unsettled_turns(&self) -> bool {
        self.state
            .lock()
            .bindings
            .iter()
            .any(|binding| binding.turns.values().any(|turn| !turn.terminal_projected))
    }

    #[cfg(test)]
    async fn ensure_inference_ownership(&self) {
        if self.inference_ownership.lock().is_some() {
            return;
        }
        let ownership = codewhale_engine::client::acquire_runtime_chat_inference_ownership().await;
        let mut current = self.inference_ownership.lock();
        if current.is_none() {
            *current = Some(ownership);
        }
    }

    fn try_ensure_inference_ownership(&self) -> Result<(), String> {
        if self.inference_ownership.lock().is_some() {
            return Ok(());
        }
        let ownership = codewhale_engine::client::try_acquire_runtime_chat_inference_ownership()
            .ok_or_else(|| {
                "Finish the active local provider work before starting Runtime Chat.".to_string()
            })?;
        let mut current = self.inference_ownership.lock();
        if current.is_none() {
            *current = Some(ownership);
        }
        Ok(())
    }

    pub(crate) fn recover_inference_ownership_for_pending_delivery(&self) -> Result<(), String> {
        if self.inference_ownership.lock().is_some() {
            return Ok(());
        }
        let ownership = codewhale_engine::client::try_acquire_runtime_chat_inference_ownership()
            .ok_or_else(|| {
                "Finish the active local turn before recovering Runtime Chat delivery.".to_string()
            })?;
        *self.inference_ownership.lock() = Some(ownership);
        Ok(())
    }

    pub(crate) fn release_inference_ownership_if_settled(&self) {
        if !self.has_any_unsettled_turns() {
            self.inference_ownership.lock().take();
        }
    }

    pub(crate) fn is_exact_prompt_replay(
        &self,
        command: &RuntimeChatPrompt,
    ) -> Result<bool, String> {
        command.validate_shape()?;
        let operation_fingerprint = fingerprint(&command.operation_key);
        let request_fingerprint = runtime_chat_request_fingerprint(command)?;
        let state = self.state.lock();
        let by_binding = state
            .bindings
            .iter()
            .position(|binding| binding.runtime_binding_id == command.runtime_binding_id);
        let by_thread = state
            .bindings
            .iter()
            .position(|binding| binding.virtual_thread_id == command.runtime_thread_id);
        let binding = match (by_binding, by_thread) {
            (None, None) => return Ok(false),
            (Some(binding_index), Some(thread_index)) if binding_index == thread_index => {
                &state.bindings[binding_index]
            }
            _ => {
                return Err(
                    "The Runtime Chat thread authority does not match its binding.".to_string(),
                );
            }
        };
        if binding.run_id != command.run_id {
            return Err("The Runtime Chat replay belongs to another run.".to_string());
        }
        let Some(turn) = binding.turns.get(&command.turn_id) else {
            return Ok(false);
        };
        if turn.operation_fingerprint == operation_fingerprint
            && turn.request_fingerprint == request_fingerprint
        {
            return Ok(true);
        }
        Err("The Runtime Chat turn binding does not match its replay.".to_string())
    }

    pub(crate) fn scope_matches(&self, target_ref: &str, session_id: &str) -> bool {
        self.target_ref.as_str() == target_ref && self.session_id.as_str() == session_id
    }

    #[cfg(test)]
    pub(crate) fn configured_default_model_for_tests(&self) -> String {
        self.config.default_model()
    }

    #[cfg(test)]
    pub(crate) fn inference_ownership_is_held_for_tests(&self) -> bool {
        self.inference_ownership.lock().is_some()
    }

    #[cfg(test)]
    pub(crate) async fn acquire_inference_ownership_for_tests(&self) {
        self.ensure_inference_ownership().await;
    }

    #[cfg(test)]
    pub(crate) async fn install_unsettled_turn_for_tests(
        &self,
        run_id: &str,
        native_thread_id: &str,
        virtual_thread_id: &str,
        virtual_turn_id: &str,
    ) -> Result<(), String> {
        self.insert_binding(RelayThreadBinding {
            run_id: run_id.to_string(),
            runtime_binding_id: "binding_test_fixture".to_string(),
            virtual_thread_id: virtual_thread_id.to_string(),
            native_thread_id: native_thread_id.to_string(),
            model: "model-1".to_string(),
            model_provider: "custom".to_string(),
            model_provider_id: "local-provider".to_string(),
            first_operation_fingerprint: fingerprint("operation-test-fixture"),
            system_prompt_fingerprint: None,
            turns: BTreeMap::from([(
                virtual_turn_id.to_string(),
                RelayTurnBinding {
                    review_request_fingerprint: None,
                    native_turn_id: "turn_test_fixture".to_string(),
                    operation_fingerprint: fingerprint("operation-test-fixture"),
                    request_fingerprint: fingerprint("request-test-fixture"),
                    terminal_projected: false,
                    start_rejected: false,
                },
            )]),
            projected_native_seq: 0,
        })
        .await
    }

    #[cfg(test)]
    pub(crate) async fn install_prompt_replay_for_tests(
        &self,
        command: &RuntimeChatPrompt,
        terminal_projected: bool,
    ) -> Result<(), String> {
        command.validate_shape()?;
        let operation_fingerprint = fingerprint(&command.operation_key);
        let request_fingerprint = runtime_chat_request_fingerprint(command)?;
        let native_thread_id = self
            .manager
            .create_thread(CreateThreadRequest {
                whale_id: None,
                child_posture: None,
                route_selection: None,
                parent_thread_id: None,
                parent_edge_kind: None,
                run_id: None,
                origin: None,
                executor: None,
                environment: None,
                agent_preset: None,
                role: None,
                role_text: None,
                operation_key: None,
                model: Some(command.model.clone()),
                model_provider: Some(command.model_provider.clone()),
                model_provider_id: Some(command.model_provider_id.clone()),
                reasoning_effort: command.reasoning_effort.clone(),
                allowed_tools: Some(Vec::new()),
                workspace: None,
                mode: Some("agent".to_string()),
                permission_posture: Some("ask".to_string()),
                allow_shell: Some(false),
                trust_mode: Some(false),
                auto_approve: Some(false),
                archived: false,
                system_prompt: Some(dedicated_chat_system_prompt(
                    command.system_prompt.as_deref(),
                )),
                task_id: None,
                dynamic_tools: Vec::new(),
                environments: Vec::new(),
                add_dirs: Vec::new(),
                disallowed_tools: Vec::new(),
            })
            .await
            .map_err(|_| "Runtime Chat could not create its replay fixture.".to_string())?
            .id;
        let native_turn_id = reserved_native_turn_id(
            &native_thread_id,
            &command.runtime_binding_id,
            &command.turn_id,
            &operation_fingerprint,
        );
        self.insert_binding(RelayThreadBinding {
            run_id: command.run_id.clone(),
            runtime_binding_id: command.runtime_binding_id.clone(),
            virtual_thread_id: command.runtime_thread_id.clone(),
            native_thread_id,
            model: command.model.clone(),
            model_provider: command.model_provider.clone(),
            model_provider_id: command.model_provider_id.clone(),
            first_operation_fingerprint: operation_fingerprint.clone(),
            system_prompt_fingerprint: command.system_prompt.as_deref().map(fingerprint),
            turns: BTreeMap::from([(
                command.turn_id.clone(),
                RelayTurnBinding {
                    review_request_fingerprint: command
                        .structured_review
                        .as_ref()
                        .map(codewhale_engine::core::engine::review::fingerprint)
                        .transpose()
                        .map_err(|error| error.to_string())?,
                    native_turn_id,
                    operation_fingerprint,
                    request_fingerprint,
                    terminal_projected,
                    start_rejected: false,
                },
            )]),
            projected_native_seq: if terminal_projected { 1 } else { 0 },
        })
        .await
    }

    fn has_unsettled_turns_for_run(&self, run_id: &str) -> bool {
        self.state.lock().bindings.iter().any(|binding| {
            binding.run_id == run_id && binding.turns.values().any(|turn| !turn.terminal_projected)
        })
    }

    pub(crate) async fn apply_prompt(&self, command: &RuntimeChatPrompt) -> Result<(), String> {
        self.ensure_account_bound()?;
        if self.authorized_run_id.lock().as_deref() != Some(command.run_id.as_str()) {
            return Err("The Runtime Chat command is not authorized for this run.".to_string());
        }
        let _apply = self.apply_lock.lock().await;
        command.validate_shape()?;
        let operation_fingerprint = fingerprint(&command.operation_key);
        let request_fingerprint = runtime_chat_request_fingerprint(command)?;
        let system_prompt_fingerprint = command.system_prompt.as_deref().map(fingerprint);
        let review_request_fingerprint = command
            .structured_review
            .as_ref()
            .map(codewhale_engine::core::engine::review::fingerprint)
            .transpose()
            .map_err(|error| error.to_string())?;

        let existing = {
            let state = self.state.lock();
            let by_binding = state
                .bindings
                .iter()
                .position(|binding| binding.runtime_binding_id == command.runtime_binding_id);
            let by_thread = state
                .bindings
                .iter()
                .position(|binding| binding.virtual_thread_id == command.runtime_thread_id);
            match (by_binding, by_thread) {
                (None, None) => None,
                (Some(binding_index), Some(thread_index)) if binding_index == thread_index => {
                    Some(state.bindings[binding_index].clone())
                }
                _ => {
                    return Err(
                        "The Runtime Chat thread authority does not match its binding.".to_string(),
                    );
                }
            }
        };
        let exact_operation_replay = existing.as_ref().is_some_and(|binding| {
            binding.turns.get(&command.turn_id).is_some_and(|turn| {
                turn.operation_fingerprint == operation_fingerprint
                    && turn.request_fingerprint == request_fingerprint
            })
        });
        if !exact_operation_replay {
            self.validate_route(command).await?;
        }
        if !exact_operation_replay && self.has_unsettled_turns_for_run(&command.run_id) {
            return Err(
                "Finish or interrupt the active Runtime Chat turn before starting another."
                    .to_string(),
            );
        }

        let binding = if let Some(binding) = existing {
            validate_existing_binding(
                &binding,
                command,
                &operation_fingerprint,
                system_prompt_fingerprint.as_deref(),
            )?;
            self.manager
                .get_thread(&binding.native_thread_id)
                .await
                .map_err(|_| "The isolated Runtime Chat thread is unavailable.".to_string())?;
            binding
        } else {
            let thread = self
                .manager
                .create_thread(CreateThreadRequest {
                    whale_id: None,
                    child_posture: None,
                    role: None,
                    role_text: None,
                    route_selection: None,
                    parent_edge_kind: None,
                    run_id: None,
                    origin: None,
                    operation_key: None,
                    model: Some(command.model.clone()),
                    model_provider: Some(command.model_provider.clone()),
                    model_provider_id: Some(command.model_provider_id.clone()),
                    reasoning_effort: command.reasoning_effort.clone(),
                    allowed_tools: Some(Vec::new()),
                    add_dirs: Vec::new(),
                    workspace: None,
                    // The native engine's existing Act loop executes a pure
                    // chat turn once its model-visible tool catalog is empty.
                    // `chat` remains the account wire mode, not a second loop.
                    mode: Some("agent".to_string()),
                    permission_posture: Some("ask".to_string()),
                    allow_shell: Some(false),
                    trust_mode: Some(false),
                    auto_approve: Some(false),
                    archived: false,
                    system_prompt: Some(dedicated_chat_system_prompt(
                        command.system_prompt.as_deref(),
                    )),
                    task_id: None,
                    parent_thread_id: None,
                    executor: None,
                    environment: None,
                    agent_preset: None,
                    dynamic_tools: Vec::new(),
                    environments: Vec::new(),
                    disallowed_tools: Vec::new(),
                })
                .await
                .map_err(|_| {
                    "Runtime Chat could not create an isolated native thread.".to_string()
                })?;
            let binding = RelayThreadBinding {
                runtime_binding_id: command.runtime_binding_id.clone(),
                run_id: command.run_id.clone(),
                virtual_thread_id: command.runtime_thread_id.clone(),
                native_thread_id: thread.id,
                model: command.model.clone(),
                model_provider: command.model_provider.clone(),
                model_provider_id: command.model_provider_id.clone(),
                first_operation_fingerprint: operation_fingerprint.clone(),
                system_prompt_fingerprint,
                turns: BTreeMap::new(),
                projected_native_seq: 0,
            };
            if let Err(error) = self.insert_binding(binding.clone()).await {
                let _ = self
                    .manager
                    .discard_empty_thread(&binding.native_thread_id)
                    .await;
                return Err(error);
            }
            binding
        };

        // Reject virtual-turn and operation-key drift before asking the native
        // manager to start anything. RuntimeThreadManager independently
        // enforces the same operation-key idempotency for crash replay.
        if let Some(existing_turn) = binding.turns.get(&command.turn_id)
            && (existing_turn.operation_fingerprint != operation_fingerprint
                || existing_turn.request_fingerprint != request_fingerprint)
        {
            return Err("The Runtime Chat turn binding does not match its replay.".to_string());
        }
        if binding.turns.iter().any(|(virtual_turn_id, turn)| {
            virtual_turn_id != &command.turn_id
                && turn.operation_fingerprint == operation_fingerprint
        }) {
            return Err("The Runtime Chat operation key belongs to another turn.".to_string());
        }

        // Preallocate and persist the exact native id before the manager may
        // submit anything to a provider. RuntimeThreadManager binds the same id
        // inside its operation-key transaction, eliminating the crash window
        // between native acceptance and relay correlation.
        let reserved_native_turn_id = reserved_native_turn_id(
            &binding.native_thread_id,
            &command.runtime_binding_id,
            &command.turn_id,
            &operation_fingerprint,
        );
        let reservation = self
            .reserve_turn(
                &command.runtime_binding_id,
                &command.runtime_thread_id,
                &command.turn_id,
                &reserved_native_turn_id,
                &operation_fingerprint,
                &request_fingerprint,
                review_request_fingerprint.as_deref(),
            )
            .await?;
        if matches!(reservation, TurnReservationDisposition::ExistingTerminal) {
            return Ok(());
        }

        // The exclusive provider-request lease is acquired only after all
        // command/route/binding validation and deterministic reservation are
        // durable, but before native Runtime can resolve Auto or dispatch any
        // provider request. At the common client seam it also blocks advisor,
        // detached-subagent, compaction, purge, and interactive requests that
        // could otherwise feed this attached CWC run.
        if let Err(error) = self.try_ensure_inference_ownership() {
            if !matches!(reservation, TurnReservationDisposition::ExistingUnsettled) {
                self.finish_turn_reservation(
                    &command.runtime_binding_id,
                    &command.runtime_thread_id,
                    &command.turn_id,
                )
                .await?;
            }
            self.release_inference_ownership_if_settled();
            return Err(error);
        }

        let admission = if let Some(review) = &command.structured_review {
            self.manager
                .start_review_turn_with_reserved_id(
                    &binding.native_thread_id,
                    codewhale_engine::runtime_threads::manager::StartReviewRequest {
                        review: review.clone(),
                        operation_key: command.operation_key.clone(),
                        account_model_owner: command.account_model_owner.clone(),
                        model: command.model.clone(),
                        model_provider: None,
                        model_provider_id: None,
                        reasoning_effort: command.reasoning_effort.clone(),
                        max_output_tokens: command
                            .max_output_tokens
                            .ok_or_else(|| "Review output allowance is required.".to_string())?,
                    },
                    &reserved_native_turn_id,
                )
                .await
        } else {
            self.manager
                .start_turn_with_reserved_id(
                    &binding.native_thread_id,
                    StartTurnRequest {
                        account_model_owner: command.account_model_owner.clone(),
                        profile_constitution: command.profile_constitution.clone(),
                        expected_workspace: None,
                        max_output_tokens: command.max_output_tokens,
                        prompt: command.prompt.clone(),
                        images: command.images.clone(),
                        operation_key: Some(command.operation_key.clone()),
                        input_summary: None,
                        model: Some(command.model.clone()),
                        reasoning_effort: command.reasoning_effort.clone(),
                        allowed_tools: Some(Vec::new()),
                        mode: Some("agent".to_string()),
                        permission_posture: Some("ask".to_string()),
                        allow_shell: Some(false),
                        trust_mode: Some(false),
                        auto_approve: Some(false),
                        dynamic_tools: Vec::new(),
                        environment_id: None,
                        model_provider: None,
                        model_provider_id: None,
                        user_command: None,
                        ask_ceiling: false,
                        shared_control: false,
                        account_connectors: None,
                    },
                    &reserved_native_turn_id,
                )
                .await
        };
        let turn = match admission {
            Ok(turn) => turn,
            Err(error) => {
                // A process may crash after the relay reservation is durable
                // but before Runtime persists its operation binding/turn. On
                // exact replay that appears as ExistingUnsettled. Settle it
                // only when the native thread snapshot positively proves the
                // deterministic turn id was never accepted; any unreadable or
                // present native record stays fail-closed and projectable.
                let native_turn_is_durable = self
                    .manager
                    .get_thread_detail(&binding.native_thread_id)
                    .await
                    .map(|detail| {
                        detail
                            .turns
                            .iter()
                            .any(|turn| turn.id == reserved_native_turn_id)
                    })
                    .unwrap_or(true);
                if !native_turn_is_durable {
                    self.finish_turn_reservation(
                        &command.runtime_binding_id,
                        &command.runtime_thread_id,
                        &command.turn_id,
                    )
                    .await?;
                }
                self.release_inference_ownership_if_settled();
                return Err(sanitized_runtime_error("start", &error));
            }
        };
        debug_assert_eq!(turn.id, reserved_native_turn_id);
        Ok(())
    }

    pub(crate) async fn interrupt(
        &self,
        run_id: &str,
        scope: &RuntimeChatControlScope,
        virtual_turn_id: &str,
    ) -> Result<(), String> {
        self.ensure_account_bound()?;
        validate_relay_id(run_id, "run id")
            .map_err(|_| "The Runtime Chat interrupt run is invalid.".to_string())?;
        validate_relay_id(&scope.runtime_binding_id, "binding id")
            .map_err(|_| "The Runtime Chat interrupt binding is invalid.".to_string())?;
        validate_virtual_thread_id(&scope.runtime_thread_id)
            .map_err(|_| "The Runtime Chat interrupt thread is invalid.".to_string())?;
        validate_virtual_turn_id(virtual_turn_id)
            .map_err(|_| "The Runtime Chat interrupt turn is invalid.".to_string())?;
        let (native_thread_id, native_turn_id) = {
            let state = self.state.lock();
            resolve_interrupt_target(&state, run_id, scope, virtual_turn_id)?
        };

        let detail = self
            .manager
            .get_thread_detail(&native_thread_id)
            .await
            .map_err(|_| "The isolated Runtime Chat thread is unavailable.".to_string())?;
        let turn = detail
            .turns
            .iter()
            .find(|turn| turn.id == native_turn_id)
            .ok_or_else(|| "The isolated Runtime Chat turn is unavailable.".to_string())?;
        if !matches!(
            turn.status,
            RuntimeTurnStatus::Queued | RuntimeTurnStatus::InProgress
        ) {
            // Exact replay after the terminal boundary is already applied.
            return Ok(());
        }
        self.manager
            .interrupt_turn(&native_thread_id, &native_turn_id)
            .await
            .map(|_| ())
            .map_err(|error| sanitized_runtime_error("interrupt", &error))
    }

    pub(crate) fn claimed_usage(&self) -> (usize, usize) {
        let raw_claims = self.claimed_projections.lock();
        let batches = self.claimed_batches.lock();
        let batch_events = batches.len();
        let batch_bytes = batches.values().fold(0usize, |acc, batch| {
            acc.saturating_add(batch.estimated_bytes)
        });
        let batch_covered: HashSet<(&str, u64)> = batches
            .iter()
            .flat_map(|((thread_id, _), batch)| {
                batch
                    .covered_seqs
                    .iter()
                    .map(move |seq| (thread_id.as_str(), *seq))
            })
            .collect();
        let extra_raw = raw_claims
            .iter()
            .filter(|(thread_id, seq)| !batch_covered.contains(&(thread_id.as_str(), *seq)))
            .count();
        (
            batch_events.saturating_add(extra_raw),
            batch_bytes.saturating_add(extra_raw.saturating_mul(RELAY_ENVELOPE_OVERHEAD_BYTES)),
        )
    }

    pub(crate) fn record_journaled_source_ids(&self, ids: impl IntoIterator<Item = String>) {
        let mut known = self.journaled_source_ids.lock();
        let mut added = false;
        for id in ids {
            if known.insert(id) {
                added = true;
            }
        }
        if added {
            self.journaled_sources_generation
                .fetch_add(1, Ordering::Release);
        }
    }

    pub(crate) fn record_unpersisted_projection(&self, projection: &RuntimeChatProjection) {
        let completed_turns = if projection.event == "turn.completed" {
            vec![(projection.native_seq, projection.virtual_turn_id.clone())]
        } else {
            Vec::new()
        };
        self.pending_cursor_repairs.lock().insert(
            projection.source_event_id.clone(),
            PendingCursorRepair {
                native_thread_id: projection.native_thread_id.clone(),
                native_seq: projection.native_seq,
                completed_turns,
            },
        );
        self.record_journaled_source_ids([projection.source_event_id.clone()]);
    }

    pub(crate) fn record_acked_cursor(&self, run_id: &str, cursor: u64) {
        self.acked_cursors
            .lock()
            .entry(run_id.to_string())
            .and_modify(|known| *known = (*known).max(cursor))
            .or_insert(cursor);
    }

    pub(crate) fn take_repaired_acked_cursors(&self) -> Vec<(String, u64)> {
        if !self.cursor_repaired_signal.swap(false, Ordering::AcqRel) {
            return Vec::new();
        }
        self.acked_cursors
            .lock()
            .iter()
            .map(|(run_id, cursor)| (run_id.clone(), *cursor))
            .collect()
    }

    pub(crate) fn ensure_journaled_sources_persisted(
        &self,
        run_id: &str,
        target_source_ids: &[&str],
    ) -> HashSet<String> {
        const MAX_SYNC_RECOVERY_PAGES_TOTAL: usize = 4;
        let mut blocked = HashSet::new();
        let tracked: Vec<String> = {
            let journaled = self.journaled_source_ids.lock();
            target_source_ids
                .iter()
                .filter(|id| journaled.contains(**id))
                .map(|id| (*id).to_string())
                .collect()
        };
        if tracked.is_empty() {
            return blocked;
        }
        let mut needs_store_lookup = HashSet::new();
        for source_id in tracked {
            let pending_repair = self.pending_cursor_repairs.lock().get(&source_id).cloned();
            if let Some(repair) = pending_repair {
                let mut repaired = true;
                for (seq, turn_id) in &repair.completed_turns {
                    if self
                        .advance_projection_cursor(&repair.native_thread_id, *seq, Some(turn_id))
                        .is_err()
                    {
                        repaired = false;
                        break;
                    }
                }
                if repaired
                    && self
                        .advance_projection_cursor(
                            &repair.native_thread_id,
                            repair.native_seq,
                            None,
                        )
                        .is_err()
                {
                    repaired = false;
                }
                if repaired {
                    self.pending_cursor_repairs.lock().remove(&source_id);
                    self.blocked_restored_sources.lock().remove(&source_id);
                    self.journaled_source_ids.lock().remove(&source_id);
                } else {
                    blocked.insert(source_id);
                }
            } else {
                needs_store_lookup.insert(source_id);
            }
        }
        if needs_store_lookup.is_empty() {
            return blocked;
        }
        let store = self.manager.job_operation_store();
        let mut known_journaled = self.journaled_source_ids.lock().clone();
        let bindings: Vec<RelayThreadBinding> = self
            .state
            .lock()
            .bindings
            .iter()
            .filter(|binding| binding.run_id == run_id)
            .cloned()
            .collect();
        let mut hit_scan_limit_or_error = false;
        let mut remaining_pages = MAX_SYNC_RECOVERY_PAGES_TOTAL;
        for binding in bindings {
            if needs_store_lookup.is_empty() {
                break;
            }
            if remaining_pages == 0 {
                hit_scan_limit_or_error = true;
                break;
            }
            let mut cursor = self
                .read_offsets
                .lock()
                .get(&binding.native_thread_id)
                .copied()
                .unwrap_or_default();
            let mut matched_ids = Vec::new();
            let mut matched_target_set = HashSet::new();
            let mut already_persisted_ids = Vec::new();
            let mut highest_matched_seq = None;
            let mut completed_turns = Vec::new();
            loop {
                if remaining_pages == 0 {
                    hit_scan_limit_or_error = true;
                    break;
                }
                remaining_pages -= 1;
                let Ok((page, next_offset)) = store.events_from_offset(
                    &binding.native_thread_id,
                    cursor.offset,
                    Some(RELAY_OFFSET_SCAN_LIMIT),
                ) else {
                    hit_scan_limit_or_error = true;
                    break;
                };
                if next_offset < cursor.offset {
                    cursor = ThreadReadCursor {
                        offset: 0,
                        epoch: cursor.epoch.saturating_add(1),
                    };
                    self.read_offsets
                        .lock()
                        .insert(binding.native_thread_id.clone(), cursor);
                    continue;
                }
                let mut all_already_projected = !page.is_empty();
                for event in &page {
                    let id = source_event_id(&binding.native_thread_id, event.seq);
                    if event.seq <= binding.projected_native_seq {
                        if known_journaled.remove(&id) {
                            already_persisted_ids.push(id.clone());
                        }
                        needs_store_lookup.remove(&id);
                        continue;
                    }
                    all_already_projected = false;
                    if needs_store_lookup.contains(&id) {
                        matched_target_set.insert(id.clone());
                        matched_ids.push((id, event.seq));
                        highest_matched_seq = Some(event.seq);
                    }
                    if let ProjectionDecision::Project(projection) =
                        project_native_event(&binding, event)
                        && projection.event == "turn.completed"
                    {
                        completed_turns.push((event.seq, projection.virtual_turn_id));
                    }
                }
                cursor.offset = next_offset;
                if all_already_projected {
                    let mut offsets = self.read_offsets.lock();
                    let entry = offsets
                        .entry(binding.native_thread_id.clone())
                        .or_insert(cursor);
                    if entry.epoch == cursor.epoch && next_offset > entry.offset {
                        entry.offset = next_offset;
                    }
                }
                if matched_target_set.len() >= needs_store_lookup.len()
                    || page.len() < RELAY_OFFSET_SCAN_LIMIT
                {
                    break;
                }
                if remaining_pages == 0 {
                    hit_scan_limit_or_error = true;
                    break;
                }
            }
            if !already_persisted_ids.is_empty() {
                let mut journaled = self.journaled_source_ids.lock();
                for id in &already_persisted_ids {
                    journaled.remove(id);
                }
                drop(journaled);
                let mut blocked_restored = self.blocked_restored_sources.lock();
                for id in already_persisted_ids {
                    blocked_restored.remove(&id);
                }
            }
            let Some(max_seq) = highest_matched_seq else {
                continue;
            };
            for (id, _) in &matched_ids {
                needs_store_lookup.remove(id);
            }
            completed_turns.retain(|(seq, _)| *seq <= max_seq);
            let mut persisted_seq = binding.projected_native_seq;
            let mut persistence_failed = false;
            for (seq, turn_id) in &completed_turns {
                if self
                    .advance_projection_cursor(&binding.native_thread_id, *seq, Some(turn_id))
                    .is_ok()
                {
                    persisted_seq = persisted_seq.max(*seq);
                } else {
                    persistence_failed = true;
                    break;
                }
            }
            if !persistence_failed
                && self
                    .advance_projection_cursor(&binding.native_thread_id, max_seq, None)
                    .is_ok()
            {
                let mut journaled = self.journaled_source_ids.lock();
                for (id, _) in &matched_ids {
                    journaled.remove(id);
                }
                drop(journaled);
                let mut blocked_restored = self.blocked_restored_sources.lock();
                for (id, _) in matched_ids {
                    blocked_restored.remove(&id);
                }
                continue;
            }
            let mut pending_to_insert = Vec::new();
            let mut persisted_to_remove = Vec::new();
            for (id, seq) in matched_ids {
                if seq <= persisted_seq {
                    persisted_to_remove.push(id);
                } else {
                    let remaining_turns = completed_turns
                        .iter()
                        .filter(|(t_seq, _)| *t_seq > persisted_seq && *t_seq <= seq)
                        .cloned()
                        .collect();
                    pending_to_insert.push((
                        id.clone(),
                        PendingCursorRepair {
                            native_thread_id: binding.native_thread_id.clone(),
                            native_seq: seq,
                            completed_turns: remaining_turns,
                        },
                    ));
                    blocked.insert(id);
                }
            }
            if !pending_to_insert.is_empty() {
                let mut repairs = self.pending_cursor_repairs.lock();
                for (id, repair) in pending_to_insert {
                    repairs.insert(id, repair);
                }
            }
            if !persisted_to_remove.is_empty() {
                let mut journaled = self.journaled_source_ids.lock();
                for id in &persisted_to_remove {
                    journaled.remove(id);
                }
                drop(journaled);
                let mut blocked_restored = self.blocked_restored_sources.lock();
                for id in persisted_to_remove {
                    blocked_restored.remove(&id);
                }
            }
        }
        if !needs_store_lookup.is_empty() {
            if hit_scan_limit_or_error {
                let mut blocked_restored = self.blocked_restored_sources.lock();
                let mut inserted_new = false;
                for id in &needs_store_lookup {
                    if blocked_restored.insert(id.clone()) {
                        inserted_new = true;
                    }
                }
                drop(blocked_restored);
                if inserted_new {
                    self.journaled_sources_generation
                        .fetch_add(1, Ordering::AcqRel);
                }
                blocked.extend(needs_store_lookup);
            } else {
                let mut journaled = self.journaled_source_ids.lock();
                for id in &needs_store_lookup {
                    journaled.remove(id);
                }
                drop(journaled);
                let mut blocked_restored = self.blocked_restored_sources.lock();
                for id in needs_store_lookup {
                    blocked_restored.remove(&id);
                }
            }
        }
        blocked
    }

    async fn repair_pending_cursors_async(&self) {
        let pending: Vec<(String, PendingCursorRepair)> = self
            .pending_cursor_repairs
            .lock()
            .iter()
            .map(|(id, repair)| (id.clone(), repair.clone()))
            .collect();
        for (source_id, repair) in pending {
            let mut repaired = true;
            for (seq, turn_id) in &repair.completed_turns {
                if self
                    .advance_projection_cursor_async(&repair.native_thread_id, *seq, Some(turn_id))
                    .await
                    .is_err()
                {
                    repaired = false;
                    break;
                }
            }
            if repaired
                && self
                    .advance_projection_cursor_async(
                        &repair.native_thread_id,
                        repair.native_seq,
                        None,
                    )
                    .await
                    .is_err()
            {
                repaired = false;
            }
            if repaired {
                let removed_repair = self
                    .pending_cursor_repairs
                    .lock()
                    .remove(&source_id)
                    .is_some();
                let removed_blocked = self.blocked_restored_sources.lock().remove(&source_id);
                self.journaled_source_ids.lock().remove(&source_id);
                if removed_repair || removed_blocked {
                    self.cursor_repaired_signal.store(true, Ordering::Release);
                }
            }
        }
    }

    async fn scan_binding_recovery_bounded(
        &self,
        binding: &RelayThreadBinding,
        current_sources_gen: u64,
        remaining_pages: &mut usize,
    ) -> Result<bool, String> {
        let cursor = self
            .read_offsets
            .lock()
            .get(&binding.native_thread_id)
            .copied()
            .unwrap_or_default();
        let mut scan_offset = self
            .recovery_scan_offsets
            .lock()
            .get(&binding.native_thread_id)
            .and_then(|(saved_gen, offset)| (*saved_gen == current_sources_gen).then_some(*offset))
            .unwrap_or(cursor.offset);
        let mut max_journaled_seq = binding.projected_native_seq;
        let mut matched_ids = Vec::new();
        let mut completed_turns = Vec::new();
        let mut scanned_pages: Vec<(u64, u64)> = Vec::new();
        let mut remaining_known = self.journaled_source_ids.lock().clone();
        let mut reached_eof = remaining_known.is_empty();
        while !reached_eof && *remaining_pages > 0 {
            *remaining_pages -= 1;
            let (page, next_offset) = self
                .manager
                .events_from_offset_async(
                    &binding.native_thread_id,
                    scan_offset,
                    Some(RELAY_OFFSET_SCAN_LIMIT),
                )
                .await
                .map_err(|_| "Runtime Chat could not read its native event ledger.".to_string())?;
            if next_offset < scan_offset {
                scan_offset = 0;
                scanned_pages.clear();
                continue;
            }
            if page.is_empty() || next_offset == scan_offset {
                reached_eof = true;
                break;
            }
            if let Some(last) = page.last() {
                scanned_pages.push((last.seq, next_offset));
            }
            for event in &page {
                let source_id = source_event_id(&binding.native_thread_id, event.seq);
                if remaining_known.remove(&source_id) {
                    matched_ids.push((source_id, event.seq));
                    if event.seq > binding.projected_native_seq {
                        max_journaled_seq = max_journaled_seq.max(event.seq);
                    }
                }
                if event.seq > binding.projected_native_seq
                    && let ProjectionDecision::Project(projection) =
                        project_native_event(binding, event)
                    && projection.event == "turn.completed"
                {
                    completed_turns.push((event.seq, projection.virtual_turn_id));
                }
            }
            scan_offset = next_offset;
            if page.len() < RELAY_OFFSET_SCAN_LIMIT || remaining_known.is_empty() {
                reached_eof = true;
                break;
            }
        }
        let mut persisted_seq = binding.projected_native_seq;
        let mut persistence_failed = false;
        if !matched_ids.is_empty() {
            if max_journaled_seq > binding.projected_native_seq {
                for (seq, virtual_turn_id) in completed_turns
                    .iter()
                    .filter(|(seq, _)| *seq <= max_journaled_seq)
                {
                    if self
                        .advance_projection_cursor_async(
                            &binding.native_thread_id,
                            *seq,
                            Some(virtual_turn_id),
                        )
                        .await
                        .is_ok()
                    {
                        persisted_seq = persisted_seq.max(*seq);
                    } else {
                        persistence_failed = true;
                        break;
                    }
                }
                if !persistence_failed && max_journaled_seq > persisted_seq {
                    if self
                        .advance_projection_cursor_async(
                            &binding.native_thread_id,
                            max_journaled_seq,
                            None,
                        )
                        .await
                        .is_ok()
                    {
                        persisted_seq = max_journaled_seq;
                    } else {
                        persistence_failed = true;
                    }
                }
            }
            let mut repaired_any = false;
            let mut known = self.journaled_source_ids.lock();
            let mut repairs = self.pending_cursor_repairs.lock();
            let mut cleared_ids = Vec::new();
            let mut failed_ids = Vec::new();
            for (id, seq) in matched_ids {
                if seq <= persisted_seq {
                    known.remove(&id);
                    if repairs.remove(&id).is_some() {
                        repaired_any = true;
                    }
                    cleared_ids.push(id);
                } else {
                    let remaining_turns = completed_turns
                        .iter()
                        .filter(|(t_seq, _)| *t_seq > persisted_seq && *t_seq <= seq)
                        .cloned()
                        .collect();
                    repairs.insert(
                        id.clone(),
                        PendingCursorRepair {
                            native_thread_id: binding.native_thread_id.clone(),
                            native_seq: seq,
                            completed_turns: remaining_turns,
                        },
                    );
                    failed_ids.push(id);
                }
            }
            drop(repairs);
            drop(known);
            let mut blocked_restored = self.blocked_restored_sources.lock();
            for id in cleared_ids {
                if blocked_restored.remove(&id) {
                    repaired_any = true;
                }
            }
            for id in failed_ids {
                blocked_restored.insert(id);
            }
            if repaired_any {
                self.cursor_repaired_signal.store(true, Ordering::Release);
            }
        }
        if let Some((_, covered_offset)) = scanned_pages
            .into_iter()
            .rfind(|(last_seq, _)| *last_seq <= persisted_seq)
        {
            let mut offsets = self.read_offsets.lock();
            let entry = offsets
                .entry(binding.native_thread_id.clone())
                .or_insert(cursor);
            if entry.epoch == cursor.epoch && covered_offset > entry.offset {
                entry.offset = covered_offset;
            }
        }
        if persistence_failed {
            return Ok(false);
        }
        if reached_eof {
            self.recovery_scan_offsets
                .lock()
                .remove(&binding.native_thread_id);
            self.reconciled_sources_generation
                .lock()
                .insert(binding.native_thread_id.clone(), current_sources_gen);
        } else {
            self.recovery_scan_offsets.lock().insert(
                binding.native_thread_id.clone(),
                (current_sources_gen, scan_offset),
            );
        }
        Ok(reached_eof)
    }

    fn clear_exhausted_blocked_restored_sources(
        &self,
        all_bindings: &[RelayThreadBinding],
        current_sources_gen: u64,
    ) {
        if self.blocked_restored_sources.lock().is_empty() {
            return;
        }
        let all_reconciled = {
            let reconciled = self.reconciled_sources_generation.lock();
            all_bindings.iter().all(|binding| {
                reconciled
                    .get(&binding.native_thread_id)
                    .copied()
                    .unwrap_or(0)
                    >= current_sources_gen
            })
        };
        if !all_reconciled {
            return;
        }
        let orphaned: Vec<String> = self.blocked_restored_sources.lock().drain().collect();
        if !orphaned.is_empty() {
            let mut known = self.journaled_source_ids.lock();
            for id in orphaned {
                known.remove(&id);
            }
            self.cursor_repaired_signal.store(true, Ordering::Release);
        }
    }

    #[cfg(test)]
    pub(crate) async fn pending_projections(&self) -> Result<Vec<RuntimeChatProjection>, String> {
        self.pending_projections_with_budget(RelayJournalBudget::unlimited())
            .await
    }

    pub(crate) async fn pending_projections_with_budget(
        &self,
        mut budget: RelayJournalBudget,
    ) -> Result<Vec<RuntimeChatProjection>, String> {
        const MAX_ASYNC_SCAN_PAGES_PER_TICK: usize = 4;
        let mut remaining_scan_pages = MAX_ASYNC_SCAN_PAGES_PER_TICK;
        let (has_owner_scope, all_bindings) = {
            let state = self.state.lock();
            (
                state.owner_scope_fingerprint.is_some(),
                state.bindings.clone(),
            )
        };
        if !has_owner_scope {
            return Ok(Vec::new());
        }
        self.repair_pending_cursors_async().await;
        let authorized_run_id = self.authorized_run_id.lock().clone();
        let current_sources_gen = self.journaled_sources_generation.load(Ordering::Acquire);
        if !self.blocked_restored_sources.lock().is_empty() {
            for binding in &all_bindings {
                if remaining_scan_pages == 0 || self.blocked_restored_sources.lock().is_empty() {
                    break;
                }
                if authorized_run_id.as_deref() == Some(binding.run_id.as_str()) {
                    continue;
                }
                let reconciled = self
                    .reconciled_sources_generation
                    .lock()
                    .get(&binding.native_thread_id)
                    .copied()
                    .unwrap_or(0);
                if reconciled >= current_sources_gen {
                    continue;
                }
                self.scan_binding_recovery_bounded(
                    binding,
                    current_sources_gen,
                    &mut remaining_scan_pages,
                )
                .await?;
            }
            self.clear_exhausted_blocked_restored_sources(&all_bindings, current_sources_gen);
        }
        let Some(authorized_run_id) = authorized_run_id else {
            return Ok(Vec::new());
        };
        if remaining_scan_pages == 0 {
            return Ok(Vec::new());
        }
        let claim_epoch = self.claim_epoch.load(Ordering::Acquire);
        let mut bindings: Vec<RelayThreadBinding> = self
            .state
            .lock()
            .bindings
            .iter()
            .filter(|binding| binding.run_id == authorized_run_id)
            .cloned()
            .collect();
        if bindings.is_empty() {
            return Ok(Vec::new());
        }
        let total_bindings = bindings.len();
        let start = self.scan_binding_cursor.load(Ordering::Relaxed) % total_bindings;
        bindings.rotate_left(start);
        struct PendingClaimBatch {
            native_thread_id: String,
            thread_batches: Vec<(RuntimeChatProjection, Vec<u64>, usize)>,
            stopped_early: bool,
            end_offset: u64,
            offset_epoch: u64,
        }
        let mut out = Vec::new();
        let mut pending_claims: Vec<PendingClaimBatch> = Vec::new();
        let mut advanced_cursor = 0usize;
        for mut binding in bindings {
            if remaining_scan_pages == 0 {
                break;
            }
            if self
                .pending_cursor_repairs
                .lock()
                .values()
                .any(|repair| repair.native_thread_id == binding.native_thread_id)
            {
                advanced_cursor += 1;
                continue;
            }
            let active_sources_gen = self.journaled_sources_generation.load(Ordering::Acquire);
            let needs_recovery_scan = !self.journaled_source_ids.lock().is_empty()
                && self
                    .reconciled_sources_generation
                    .lock()
                    .get(&binding.native_thread_id)
                    .copied()
                    .unwrap_or(0)
                    < active_sources_gen;
            if !needs_recovery_scan {
                let blocked = self
                    .blocked_capacity_waits
                    .lock()
                    .get(&binding.native_thread_id)
                    .copied();
                if let Some((needed_bytes, integrity)) = blocked {
                    if !budget.can_reserve(needed_bytes, integrity) {
                        advanced_cursor += 1;
                        continue;
                    }
                    self.blocked_capacity_waits
                        .lock()
                        .remove(&binding.native_thread_id);
                }
            }
            self.manager
                .flush_recovery_receipts(std::slice::from_ref(&binding.native_thread_id))
                .await
                .map_err(|_| "Runtime Chat could not read its native event ledger.".to_string())?;
            if needs_recovery_scan {
                let reached_eof = self
                    .scan_binding_recovery_bounded(
                        &binding,
                        active_sources_gen,
                        &mut remaining_scan_pages,
                    )
                    .await?;
                if let Some(fresh) = self
                    .state
                    .lock()
                    .bindings
                    .iter()
                    .find(|candidate| {
                        candidate.run_id == authorized_run_id
                            && candidate.native_thread_id == binding.native_thread_id
                    })
                    .cloned()
                {
                    binding = fresh;
                } else {
                    advanced_cursor += 1;
                    continue;
                }
                if !reached_eof
                    || self
                        .pending_cursor_repairs
                        .lock()
                        .values()
                        .any(|repair| repair.native_thread_id == binding.native_thread_id)
                {
                    advanced_cursor += 1;
                    break;
                }
                if remaining_scan_pages == 0 {
                    break;
                }
            }
            let mut cursor = self
                .read_offsets
                .lock()
                .get(&binding.native_thread_id)
                .copied()
                .unwrap_or_default();
            remaining_scan_pages -= 1;
            let (mut events, mut end_offset) = self
                .manager
                .events_from_offset_async(
                    &binding.native_thread_id,
                    cursor.offset,
                    Some(RELAY_OFFSET_SCAN_LIMIT),
                )
                .await
                .map_err(|_| "Runtime Chat could not read its native event ledger.".to_string())?;
            if end_offset < cursor.offset {
                cursor = ThreadReadCursor {
                    offset: 0,
                    epoch: cursor.epoch.saturating_add(1),
                };
                self.read_offsets
                    .lock()
                    .insert(binding.native_thread_id.clone(), cursor);
                if remaining_scan_pages == 0 {
                    break;
                }
                remaining_scan_pages -= 1;
                (events, end_offset) = self
                    .manager
                    .events_from_offset_async(
                        &binding.native_thread_id,
                        0,
                        Some(RELAY_OFFSET_SCAN_LIMIT),
                    )
                    .await
                    .map_err(|_| {
                        "Runtime Chat could not read its native event ledger.".to_string()
                    })?;
            }
            let claimed_snapshot: HashSet<u64> = self
                .claimed_projections
                .lock()
                .iter()
                .filter(|(thread, _)| thread == &binding.native_thread_id)
                .map(|(_, seq)| *seq)
                .collect();
            if let Some(fresh) = self
                .state
                .lock()
                .bindings
                .iter()
                .find(|candidate| {
                    candidate.run_id == authorized_run_id
                        && candidate.native_thread_id == binding.native_thread_id
                })
                .cloned()
            {
                binding = fresh;
            } else {
                advanced_cursor += 1;
                continue;
            }
            while events
                .last()
                .is_some_and(|event| event.seq <= binding.projected_native_seq)
            {
                let advanced = end_offset > cursor.offset;
                if advanced {
                    cursor.offset = end_offset;
                    let mut offsets = self.read_offsets.lock();
                    let entry = offsets
                        .entry(binding.native_thread_id.clone())
                        .or_insert(cursor);
                    if entry.epoch == cursor.epoch && end_offset > entry.offset {
                        entry.offset = end_offset;
                    }
                }
                if events.len() < RELAY_OFFSET_SCAN_LIMIT || !advanced || remaining_scan_pages == 0
                {
                    events.clear();
                    break;
                }
                remaining_scan_pages -= 1;
                (events, end_offset) = self
                    .manager
                    .events_from_offset_async(
                        &binding.native_thread_id,
                        cursor.offset,
                        Some(RELAY_OFFSET_SCAN_LIMIT),
                    )
                    .await
                    .map_err(|_| {
                        "Runtime Chat could not read its native event ledger.".to_string()
                    })?;
            }
            advanced_cursor += 1;
            let mut thread_batches: Vec<(RuntimeChatProjection, Vec<u64>, usize)> = Vec::new();
            let mut stopped_early = false;
            for event in events {
                if event.seq <= binding.projected_native_seq {
                    continue;
                }
                if claimed_snapshot.contains(&event.seq) {
                    stopped_early = true;
                    break;
                }
                match project_native_event(&binding, &event) {
                    ProjectionDecision::Project(projection) => {
                        let mut projection = *projection;
                        let coalesced = if projection.event == "item.delta"
                            && projection.payload.get("kind").and_then(Value::as_str)
                                == Some("agent_message")
                        {
                            if let Some((last_proj, last_seqs, last_bytes)) =
                                thread_batches.last_mut()
                            {
                                if last_proj.event == "item.delta"
                                    && last_proj.virtual_turn_id == projection.virtual_turn_id
                                    && last_proj.payload.get("kind").and_then(Value::as_str)
                                        == Some("agent_message")
                                {
                                    if let (Some(existing), Some(incoming)) = (
                                        last_proj.payload.get("delta").and_then(Value::as_str),
                                        projection.payload.get("delta").and_then(Value::as_str),
                                    ) {
                                        let merged = format!("{existing}{incoming}");
                                        let mut candidate = last_proj.clone();
                                        candidate.native_seq = projection.native_seq;
                                        candidate.source_event_id =
                                            projection.source_event_id.clone();
                                        candidate.timestamp = projection.timestamp.clone();
                                        candidate.payload = json!({
                                            "kind": "agent_message",
                                            "delta": merged,
                                        });
                                        let candidate_bytes =
                                            estimated_projection_bytes(&candidate);
                                        if candidate_bytes <= RELAY_DELTA_COALESCE_BYTE_CAP
                                            && budget.try_grow_last(
                                                *last_bytes,
                                                candidate_bytes,
                                                false,
                                            )
                                        {
                                            *last_proj = candidate;
                                            *last_bytes = candidate_bytes;
                                            last_seqs.push(event.seq);
                                            true
                                        } else {
                                            false
                                        }
                                    } else {
                                        false
                                    }
                                } else {
                                    false
                                }
                            } else {
                                false
                            }
                        } else {
                            false
                        };
                        if !coalesced {
                            let integrity = projection_is_integrity_critical(projection.event);
                            let (ordinary_event_cap, ordinary_byte_cap) = budget.caps(false);
                            let seq_for_wire = budget.next_seq;
                            let mut wire_bytes =
                                encoded_projection_wire_bytes(&projection, seq_for_wire);
                            if !integrity && ordinary_event_cap > 0 && ordinary_byte_cap > 0 {
                                let max_single_bytes =
                                    RELAY_MAX_PROJECTION_ENVELOPE_BYTES.min(ordinary_byte_cap);
                                if wire_bytes > max_single_bytes {
                                    if clamp_delta_projection(
                                        &mut projection,
                                        seq_for_wire,
                                        max_single_bytes,
                                    ) {
                                        wire_bytes = encoded_projection_wire_bytes(
                                            &projection,
                                            seq_for_wire,
                                        );
                                    } else if thread_batches.is_empty() {
                                        self.advance_projection_cursor_async(
                                            &binding.native_thread_id,
                                            event.seq,
                                            None,
                                        )
                                        .await?;
                                        continue;
                                    } else {
                                        stopped_early = true;
                                        break;
                                    }
                                }
                            }
                            let est_bytes = estimated_projection_bytes(&projection).min(wire_bytes);
                            if !budget.try_reserve(est_bytes, integrity) {
                                if thread_batches.is_empty() {
                                    self.blocked_capacity_waits.lock().insert(
                                        binding.native_thread_id.clone(),
                                        (est_bytes, integrity),
                                    );
                                }
                                stopped_early = true;
                                break;
                            }
                            thread_batches.push((projection, vec![event.seq], est_bytes));
                        }
                    }
                    ProjectionDecision::Skip => {
                        if thread_batches.is_empty() {
                            self.advance_projection_cursor_async(
                                &binding.native_thread_id,
                                event.seq,
                                None,
                            )
                            .await?;
                        }
                    }
                    ProjectionDecision::WaitForTurnBinding => {
                        stopped_early = true;
                        break;
                    }
                }
            }
            if thread_batches.is_empty() {
                if !stopped_early {
                    let mut offsets = self.read_offsets.lock();
                    let entry = offsets
                        .entry(binding.native_thread_id.clone())
                        .or_insert(cursor);
                    if entry.epoch == cursor.epoch && end_offset > entry.offset {
                        entry.offset = end_offset;
                    }
                }
                continue;
            }
            pending_claims.push(PendingClaimBatch {
                native_thread_id: binding.native_thread_id,
                thread_batches,
                stopped_early,
                end_offset,
                offset_epoch: cursor.epoch,
            });
        }
        self.scan_binding_cursor.store(
            (start + advanced_cursor) % total_bindings,
            Ordering::Relaxed,
        );
        if !self.blocked_restored_sources.lock().is_empty() {
            let latest_bindings = self.state.lock().bindings.clone();
            let latest_gen = self.journaled_sources_generation.load(Ordering::Acquire);
            self.clear_exhausted_blocked_restored_sources(&latest_bindings, latest_gen);
        }
        {
            let mut claimed = self.claimed_projections.lock();
            let mut batches = self.claimed_batches.lock();
            if self.claim_epoch.load(Ordering::Acquire) != claim_epoch {
                return Ok(Vec::new());
            }
            let state = self.state.lock();
            for PendingClaimBatch {
                native_thread_id,
                thread_batches,
                stopped_early,
                end_offset,
                offset_epoch,
            } in pending_claims
            {
                let live_projected_seq = state
                    .bindings
                    .iter()
                    .find(|binding| {
                        binding.run_id == authorized_run_id
                            && binding.native_thread_id == native_thread_id
                    })
                    .map(|binding| binding.projected_native_seq);
                let Some(live_projected_seq) = live_projected_seq else {
                    continue;
                };
                let stale = thread_batches.iter().any(|(_, covered_seqs, _)| {
                    covered_seqs.iter().any(|seq| {
                        *seq <= live_projected_seq
                            || claimed.contains(&(native_thread_id.clone(), *seq))
                    })
                });
                if stale {
                    continue;
                }
                let claim_generation = self.next_claim_generation.fetch_add(1, Ordering::Relaxed);
                let last_idx = thread_batches.len() - 1;
                for (idx, (mut projection, covered_seqs, estimated_bytes)) in
                    thread_batches.into_iter().enumerate()
                {
                    projection.claim_generation = claim_generation;
                    for seq in &covered_seqs {
                        claimed.insert((native_thread_id.clone(), *seq));
                    }
                    batches.insert(
                        (native_thread_id.clone(), projection.native_seq),
                        ClaimedProjectionBatch {
                            covered_seqs,
                            estimated_bytes,
                            end_offset: (!stopped_early && idx == last_idx).then_some(end_offset),
                            offset_epoch,
                        },
                    );
                    out.push(projection);
                }
            }
        }
        Ok(out)
    }

    pub(crate) fn mark_projected(
        &self,
        native_thread_id: &str,
        native_seq: u64,
        virtual_turn_id: &str,
        event: &str,
    ) -> Result<(), String> {
        self.blocked_capacity_waits.lock().remove(native_thread_id);
        let result = self.advance_projection_cursor(
            native_thread_id,
            native_seq,
            (event == "turn.completed").then_some(virtual_turn_id),
        );
        let batch = self
            .claimed_batches
            .lock()
            .remove(&(native_thread_id.to_string(), native_seq));
        let has_earlier_claims = {
            let mut claimed = self.claimed_projections.lock();
            if let Some(batch) = &batch {
                for seq in &batch.covered_seqs {
                    claimed.remove(&(native_thread_id.to_string(), *seq));
                }
            }
            claimed.remove(&(native_thread_id.to_string(), native_seq));
            claimed
                .iter()
                .any(|(thread, seq)| thread == native_thread_id && *seq < native_seq)
        };
        if result.is_ok()
            && !has_earlier_claims
            && let Some(ClaimedProjectionBatch {
                end_offset: Some(offset),
                offset_epoch,
                ..
            }) = batch
        {
            let mut offsets = self.read_offsets.lock();
            let entry = offsets
                .entry(native_thread_id.to_string())
                .or_insert(ThreadReadCursor {
                    offset: 0,
                    epoch: offset_epoch,
                });
            if entry.epoch == offset_epoch && offset > entry.offset {
                entry.offset = offset;
            }
        }
        result
    }

    pub(crate) fn release_projection(&self, native_thread_id: &str, native_seq: u64) {
        self.blocked_capacity_waits.lock().remove(native_thread_id);
        let batch = {
            let mut batches = self.claimed_batches.lock();
            let removed = batches.remove(&(native_thread_id.to_string(), native_seq));
            for ((thread, seq), other) in batches.iter_mut() {
                if thread == native_thread_id && *seq > native_seq {
                    other.end_offset = None;
                }
            }
            removed
        };
        let mut claimed = self.claimed_projections.lock();
        if let Some(batch) = batch {
            for seq in batch.covered_seqs {
                claimed.remove(&(native_thread_id.to_string(), seq));
            }
        }
        claimed.remove(&(native_thread_id.to_string(), native_seq));
    }

    pub(crate) fn release_projections_from(
        &self,
        native_thread_id: &str,
        min_native_seq: u64,
        claim_generation: u64,
    ) {
        self.blocked_capacity_waits.lock().remove(native_thread_id);
        if claim_generation > 0 {
            let mut min_valid = self.min_valid_claim_generation.lock();
            let next_valid = claim_generation.saturating_add(1);
            min_valid
                .entry(native_thread_id.to_string())
                .and_modify(|current| *current = (*current).max(next_valid))
                .or_insert(next_valid);
        }
        let mut to_release = Vec::new();
        {
            let mut batches = self.claimed_batches.lock();
            let keys: Vec<(String, u64)> = batches
                .keys()
                .filter(|(thread, seq)| thread == native_thread_id && *seq >= min_native_seq)
                .cloned()
                .collect();
            for key in keys {
                if let Some(batch) = batches.remove(&key) {
                    to_release.push((key.1, batch));
                }
            }
        }
        let mut claimed = self.claimed_projections.lock();
        for (seq, batch) in to_release {
            for covered in batch.covered_seqs {
                claimed.remove(&(native_thread_id.to_string(), covered));
            }
            claimed.remove(&(native_thread_id.to_string(), seq));
        }
        claimed.remove(&(native_thread_id.to_string(), min_native_seq));
    }

    pub(crate) fn is_stale_projection(
        &self,
        native_thread_id: &str,
        claim_generation: u64,
    ) -> bool {
        claim_generation > 0
            && self
                .min_valid_claim_generation
                .lock()
                .get(native_thread_id)
                .is_some_and(|min_valid| claim_generation < *min_valid)
    }

    pub(crate) fn release_all_projection_claims(&self) {
        let mut claimed = self.claimed_projections.lock();
        let mut batches = self.claimed_batches.lock();
        self.claim_epoch.fetch_add(1, Ordering::AcqRel);
        batches.clear();
        claimed.clear();
        self.min_valid_claim_generation.lock().clear();
    }

    #[cfg(test)]
    pub(crate) fn install_projection_claim_for_tests(
        &self,
        native_thread_id: &str,
        native_seq: u64,
    ) {
        self.claimed_projections
            .lock()
            .insert((native_thread_id.to_string(), native_seq));
    }

    #[cfg(test)]
    pub(crate) fn projection_is_claimed_for_tests(
        &self,
        native_thread_id: &str,
        native_seq: u64,
    ) -> bool {
        self.claimed_projections
            .lock()
            .contains(&(native_thread_id.to_string(), native_seq))
    }

    #[cfg(test)]
    pub(crate) fn has_journaled_source_id_for_tests(&self, source_event_id: &str) -> bool {
        self.journaled_source_ids.lock().contains(source_event_id)
    }

    #[cfg(test)]
    pub(crate) fn inject_state_persist_failures_for_tests(&self, count: usize) {
        inject_state_persist_failures(&self.state_path, count);
    }

    #[cfg(test)]
    pub(crate) async fn create_native_thread_for_tests(&self) -> String {
        self.manager
            .create_thread(CreateThreadRequest::default())
            .await
            .unwrap()
            .id
    }

    #[cfg(test)]
    pub(crate) async fn append_native_delta_for_tests(&self, native_thread_id: &str, delta: &str) {
        let runtime_dir = self.state_path.parent().unwrap().join("runtime");
        let store =
            codewhale_engine::runtime_threads::RuntimeThreadStore::open(runtime_dir).unwrap();
        store
            .append_event(
                native_thread_id,
                Some("turn_test_fixture"),
                None,
                "item.delta",
                json!({ "kind": "agent_message", "delta": delta }),
            )
            .await
            .unwrap();
    }

    #[cfg(test)]
    async fn native_turn_count_for_binding_for_tests(&self, runtime_binding_id: &str) -> usize {
        let native_thread_id = self
            .state
            .lock()
            .bindings
            .iter()
            .find(|binding| binding.runtime_binding_id == runtime_binding_id)
            .map(|binding| binding.native_thread_id.clone())
            .expect("test binding exists");
        self.manager
            .get_thread_detail(&native_thread_id)
            .await
            .expect("test native thread detail")
            .turns
            .len()
    }

    async fn validate_route(&self, command: &RuntimeChatPrompt) -> Result<(), String> {
        if let Some(owner) = &command.account_model_owner {
            let expected = owner_scope_fingerprint(owner, &self.target_ref, &self.session_id);
            if self.state.lock().owner_scope_fingerprint.as_deref() != Some(expected.as_str()) {
                return Err("The agent model belongs to another account.".to_string());
            }
            return codewhale_engine::client::CodewhaleClient::bind_account_model_owner(
                (*self.config).clone(),
                owner,
            )
            .await
            .map(|_| ())
            .map_err(|error| error.to_string());
        }
        let catalog = self.catalog("a2345678901234567890123456789012")?;
        let provider = catalog
            .get("providers")
            .and_then(Value::as_array)
            .and_then(|providers| providers.first())
            .ok_or_else(|| "The active Runtime Chat route is unavailable.".to_string())?;
        let route_matches = provider.get("id").and_then(Value::as_str)
            == Some(command.model_provider.as_str())
            && provider.get("modelProviderId").and_then(Value::as_str)
                == Some(command.model_provider_id.as_str())
            && provider
                .get("models")
                .and_then(Value::as_array)
                .is_some_and(|models| {
                    models.iter().any(|model| {
                        model.get("id").and_then(Value::as_str) == Some(command.model.as_str())
                            && (command.images.is_empty()
                                || model.get("imageInput").and_then(Value::as_str)
                                    == Some("supported"))
                    })
                });
        if command.max_output_tokens.is_some()
            && !provider
                .get("models")
                .and_then(Value::as_array)
                .is_some_and(|models| {
                    models.iter().any(|model| {
                        model.get("id").and_then(Value::as_str) == Some(command.model.as_str())
                            && model.get("outputTokenLimit").and_then(Value::as_str)
                                == Some("supported")
                    })
                })
        {
            return Err(
                "The selected Runtime Chat route does not support maxOutputTokens.".to_string(),
            );
        }
        if !route_matches {
            return Err(
                "The requested Runtime Chat route is not the active ready route.".to_string(),
            );
        }
        Ok(())
    }

    async fn insert_binding(&self, binding: RelayThreadBinding) -> Result<(), String> {
        self.persist_state_update(
            "Runtime Chat could not persist its private thread binding.",
            move |state| {
                if state.owner_scope_fingerprint.is_none() {
                    return Err("The Runtime Chat account owner is not established.".to_string());
                }
                if state.bindings.iter().any(|existing| {
                    existing.runtime_binding_id == binding.runtime_binding_id
                        || existing.virtual_thread_id == binding.virtual_thread_id
                }) {
                    return Err(
                        "The Runtime Chat thread binding changed while it was being created."
                            .to_string(),
                    );
                }
                state.bindings.push(binding);
                Ok(())
            },
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn reserve_turn(
        &self,
        runtime_binding_id: &str,
        virtual_thread_id: &str,
        virtual_turn_id: &str,
        native_turn_id: &str,
        operation_fingerprint: &str,
        request_fingerprint: &str,
        review_request_fingerprint: Option<&str>,
    ) -> Result<TurnReservationDisposition, String> {
        validate_native_record_id(native_turn_id, "native turn id")
            .map_err(public_validation_error)?;
        validate_fingerprint(request_fingerprint).map_err(public_validation_error)?;
        if let Some(fingerprint) = review_request_fingerprint {
            validate_fingerprint(fingerprint).map_err(public_validation_error)?;
        }
        let runtime_binding_id = runtime_binding_id.to_string();
        let virtual_thread_id = virtual_thread_id.to_string();
        let virtual_turn_id = virtual_turn_id.to_string();
        let native_turn_id = native_turn_id.to_string();
        let operation_fingerprint = operation_fingerprint.to_string();
        let request_fingerprint = request_fingerprint.to_string();
        let review_request_fingerprint = review_request_fingerprint.map(str::to_string);
        self.persist_state_update(
            "Runtime Chat could not persist its private turn reservation.",
            move |state| {
                let binding = state
                    .bindings
                    .iter_mut()
                    .find(|binding| {
                        binding.runtime_binding_id == runtime_binding_id
                            && binding.virtual_thread_id == virtual_thread_id
                    })
                    .ok_or_else(|| "The Runtime Chat thread binding disappeared.".to_string())?;
                if let Some(existing) = binding.turns.get_mut(&virtual_turn_id) {
                    if existing.operation_fingerprint == operation_fingerprint
                        && existing.request_fingerprint == request_fingerprint
                        && existing.native_turn_id == native_turn_id
                        && existing.review_request_fingerprint.as_deref()
                            == review_request_fingerprint.as_deref()
                    {
                        // A retry after a proven pre-dispatch failure reopens
                        // the same deterministic reservation. Any accepted or
                        // replayed native turn is therefore unsettled again
                        // until its terminal event is durably projected.
                        let disposition = if existing.terminal_projected && existing.start_rejected
                        {
                            TurnReservationDisposition::Reopened
                        } else if existing.terminal_projected {
                            TurnReservationDisposition::ExistingTerminal
                        } else {
                            TurnReservationDisposition::ExistingUnsettled
                        };
                        if matches!(disposition, TurnReservationDisposition::Reopened) {
                            existing.terminal_projected = false;
                            existing.start_rejected = false;
                        }
                        return Ok(disposition);
                    }
                    return Err(
                        "The Runtime Chat turn binding does not match its replay.".to_string()
                    );
                }
                if binding
                    .turns
                    .values()
                    .any(|turn| turn.operation_fingerprint == operation_fingerprint)
                {
                    return Err(
                        "The Runtime Chat operation key belongs to another turn.".to_string()
                    );
                }
                binding.turns.insert(
                    virtual_turn_id,
                    RelayTurnBinding {
                        review_request_fingerprint,
                        native_turn_id,
                        operation_fingerprint,
                        request_fingerprint,
                        terminal_projected: false,
                        start_rejected: false,
                    },
                );
                Ok(TurnReservationDisposition::New)
            },
        )
        .await
    }

    async fn finish_turn_reservation(
        &self,
        runtime_binding_id: &str,
        virtual_thread_id: &str,
        virtual_turn_id: &str,
    ) -> Result<(), String> {
        let runtime_binding_id = runtime_binding_id.to_string();
        let virtual_thread_id = virtual_thread_id.to_string();
        let virtual_turn_id = virtual_turn_id.to_string();
        self.persist_state_update(
            "Runtime Chat could not settle its rejected turn reservation.",
            move |state| {
                let turn = state
                    .bindings
                    .iter_mut()
                    .find(|binding| {
                        binding.runtime_binding_id == runtime_binding_id
                            && binding.virtual_thread_id == virtual_thread_id
                    })
                    .and_then(|binding| binding.turns.get_mut(&virtual_turn_id))
                    .ok_or_else(|| "The Runtime Chat turn reservation disappeared.".to_string())?;
                turn.terminal_projected = true;
                turn.start_rejected = true;
                Ok(())
            },
        )
        .await
    }

    fn advance_projection_cursor(
        &self,
        native_thread_id: &str,
        native_seq: u64,
        terminal_virtual_turn_id: Option<&str>,
    ) -> Result<(), String> {
        self.persist_state_update_blocking(
            "Runtime Chat could not persist its event cursor.",
            |state| {
                persist_projection_cursor(
                    state,
                    native_thread_id,
                    native_seq,
                    terminal_virtual_turn_id,
                )
            },
        )
    }

    async fn advance_projection_cursor_async(
        &self,
        native_thread_id: &str,
        native_seq: u64,
        terminal_virtual_turn_id: Option<&str>,
    ) -> Result<(), String> {
        let native_thread_id = native_thread_id.to_string();
        let terminal_virtual_turn_id = terminal_virtual_turn_id.map(str::to_string);
        self.persist_state_update(
            "Runtime Chat could not persist its event cursor.",
            move |state| {
                persist_projection_cursor(
                    state,
                    &native_thread_id,
                    native_seq,
                    terminal_virtual_turn_id.as_deref(),
                )
            },
        )
        .await
    }

    async fn persist_state_update<T>(
        &self,
        persistence_error: &'static str,
        update: impl FnOnce(&mut RelayState) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String>
    where
        T: Send + 'static,
    {
        let host = self.clone();
        tokio::task::spawn_blocking(move || {
            host.persist_state_update_blocking(persistence_error, update)
        })
        .await
        .map_err(|_| persistence_error.to_string())?
    }

    fn persist_state_update_blocking<T>(
        &self,
        persistence_error: &'static str,
        update: impl FnOnce(&mut RelayState) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut current = self.state.lock();
        let mut candidate = current.clone();
        let output = update(&mut candidate)?;
        persist_state(&self.state_path, &candidate).map_err(|_| persistence_error.to_string())?;
        *current = candidate;
        Ok(output)
    }

    fn ensure_account_bound(&self) -> Result<(), String> {
        if self.state.lock().owner_scope_fingerprint.is_none() {
            return Err("The Runtime Chat account owner is not established.".to_string());
        }
        Ok(())
    }
}

impl RuntimeChatPrompt {
    pub(crate) fn validate_shape(&self) -> Result<(), String> {
        if let Some(review) = &self.structured_review {
            codewhale_engine::core::engine::review::validate(review)
                .map_err(|error| error.to_string())?;
            if self.account_model_owner.is_none()
                || !self.prompt.is_empty()
                || !self.images.is_empty()
                || self.profile_constitution.is_some()
                || self.system_prompt.is_some()
                || !self
                    .max_output_tokens
                    .is_some_and(|value| (256..=8192).contains(&value.get()))
            {
                return Err("A native review requires an account model and bounded output, with no Chat prompt, images or caller instructions.".to_string());
            }
        }
        if let Some(owner) = &self.account_model_owner {
            validate_owner_component(owner, "account")?;
            if self.model_provider != "codewhale"
                || self.model_provider_id != "codewhale"
                || !self.model.contains('/')
                || self.model.starts_with("codewhale/")
                || !self.images.is_empty()
                || self.reasoning_effort.is_some()
            {
                return Err(
                    "The agent model requires an exact account provider and model.".to_string(),
                );
            }
        }
        codewhale_engine::image_attach::prepare_runtime_images(&self.images)
            .map_err(|error| error.to_string())?;
        if !self.images.is_empty() && self.model.trim().eq_ignore_ascii_case("auto") {
            return Err(
                "Image inputs require an exact named model; Auto is unavailable for images."
                    .to_string(),
            );
        }
        if self.command_type != "prompt.request" {
            return Err("Codewhale sent an unsupported Runtime Chat command.".to_string());
        }
        validate_relay_id(&self.run_id, "run id").map_err(public_validation_error)?;
        validate_virtual_turn_id(&self.turn_id).map_err(public_validation_error)?;
        validate_operation_key(&self.operation_key).map_err(public_validation_error)?;
        validate_relay_id(&self.runtime_binding_id, "binding id")
            .map_err(public_validation_error)?;
        validate_virtual_thread_id(&self.runtime_thread_id).map_err(public_validation_error)?;
        validate_model_id(&self.model).map_err(public_validation_error)?;
        validate_route_id(&self.model_provider, "provider id").map_err(public_validation_error)?;
        validate_route_id(&self.model_provider_id, "model-provider id")
            .map_err(public_validation_error)?;
        if self.structured_review.is_none()
            && (self.prompt.trim().is_empty()
                || self.prompt.len() > 128 * 1024
                || self.prompt.contains('\0'))
        {
            return Err("The Runtime Chat prompt is empty or oversized.".to_string());
        }
        if let Some(snapshot) = &self.profile_constitution {
            snapshot.validate().map_err(|error| error.to_string())?;
            if self
                .account_model_owner
                .as_ref()
                .is_some_and(|owner| &snapshot.account_id != owner)
            {
                return Err(
                    "The profile constitution and agent model must belong to the same account."
                        .to_string(),
                );
            }
        }
        if let Some(system_prompt) = self.system_prompt.as_deref()
            && (system_prompt.trim().is_empty()
                || system_prompt.len() > 64_000
                || system_prompt.contains('\0'))
        {
            return Err("The Runtime Chat system instructions are invalid.".to_string());
        }
        if !self.allowed_tools.is_empty() {
            return Err("Runtime-backed Chat does not grant work-execution tools.".to_string());
        }
        if self.mode != "chat" || self.requested_mode != "chat" {
            return Err("Runtime relay turns must use Chat mode.".to_string());
        }
        if let Some(reasoning) = self.reasoning_effort.as_deref()
            && codewhale_engine::reasoning_preference::ReasoningEffort::parse_strict(reasoning)
                .is_err()
        {
            return Err("The Runtime Chat reasoning effort is invalid.".to_string());
        }
        validate_relay_id(&self.workspace.id, "workspace id").map_err(public_validation_error)?;
        validate_relay_id(&self.workspace.target_ref, "target reference")
            .map_err(public_validation_error)?;
        Ok(())
    }
}

impl RuntimeChatControlScope {
    pub(crate) fn validate_for_turn(&self, virtual_turn_id: &str) -> Result<(), String> {
        validate_relay_id(&self.runtime_binding_id, "binding id")
            .map_err(public_validation_error)?;
        validate_virtual_thread_id(&self.runtime_thread_id).map_err(public_validation_error)?;
        validate_virtual_turn_id(virtual_turn_id).map_err(public_validation_error)
    }
}

pub(crate) fn dedicated_chat_system_prompt(account_instructions: Option<&str>) -> String {
    match account_instructions
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(instructions) => format!(
            "{ISOLATED_CHAT_SYSTEM_PROMPT}\n\n<account_chat_instructions>\n{instructions}\n</account_chat_instructions>"
        ),
        None => ISOLATED_CHAT_SYSTEM_PROMPT.to_string(),
    }
}

fn isolated_chat_execution_config(
    config: &Config,
    private_dir: &Path,
) -> Result<(Config, PathBuf), String> {
    let workspace = private_dir.join("chat-workspace");
    let context_dir = private_dir.join("prompt-context");
    let skills_dir = context_dir.join("skills-empty");
    fs::create_dir_all(&workspace)
        .and_then(|()| fs::create_dir_all(&skills_dir))
        .map_err(|_| "Runtime Chat could not prepare its isolated Chat context.".to_string())?;
    #[cfg(unix)]
    {
        // A mount that assigns modes itself refuses every `chmod`; the context
        // directories are linked only from this session either way.
        for path in [&workspace, &context_dir, &skills_dir] {
            codewhale_config::private_directory::tighten_mode(path, 0o700).map_err(|_| {
                "Runtime Chat could not protect its isolated Chat context.".to_string()
            })?;
        }
    }

    let mut execution = config.clone();
    execution.runtime_chat_isolated = true;
    execution.skills_dir = Some(skills_dir.to_string_lossy().into_owned());
    execution.instructions = None;
    execution.mcp_config_path = Some(
        context_dir
            .join("mcp-disabled.json")
            .to_string_lossy()
            .into_owned(),
    );
    execution.memory = Some(MemoryConfig {
        enabled: Some(false),
        backend: Some(MemoryBackend::Off),
    });
    execution.memory_path = Some(
        context_dir
            .join("memory-disabled.md")
            .to_string_lossy()
            .into_owned(),
    );
    execution.context.project_pack = Some(false);
    execution
        .skills
        .get_or_insert_with(SkillsConfig::default)
        .scan_codewhale_only = Some(true);
    Ok((execution, workspace))
}

#[derive(Debug)]
struct RelayScopeLock {
    _file: File,
}

impl RelayScopeLock {
    fn acquire(path: &Path) -> Result<Self> {
        if fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
            bail!("refusing a symlinked Runtime Chat owner lock");
        }
        let mut options = fs::OpenOptions::new();
        options.read(true).write(true).create(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt as _;
            use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
            options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        }
        let file = options.open(path).context("open Runtime Chat owner lock")?;
        if !file
            .metadata()
            .context("inspect Runtime Chat owner lock")?
            .file_type()
            .is_file()
        {
            bail!("Runtime Chat owner lock is not a regular file");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            file.set_permissions(fs::Permissions::from_mode(0o600))
                .context("protect Runtime Chat owner lock")?;
        }
        // Same-process drop-then-reopen can observe contention for a brief
        // window while the previous fd is still closing (#5735). Retry only
        // that contention; a lock that stays held is still ownership.
        let deadline = Instant::now() + Duration::from_millis(25);
        loop {
            match codewhale_util::lock::try_lock_exclusive(&file) {
                Ok(()) => break,
                Err(error) if codewhale_util::lock::is_contention(&error) => {
                    if Instant::now() >= deadline {
                        return Err(error).context("acquire Runtime Chat owner lock");
                    }
                    std::thread::yield_now();
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(error) => {
                    return Err(error).context("acquire Runtime Chat owner lock");
                }
            }
        }
        Ok(Self { _file: file })
    }
}

impl Drop for RelayScopeLock {
    fn drop(&mut self) {
        // close() also releases, but unlocking first lets a same-process
        // reopen proceed without racing the previous fd's teardown (#5735).
        codewhale_util::lock::unlock(&self._file);
    }
}

fn load_state(path: &Path) -> Result<RelayState> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).context("decode Runtime Chat binding state"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(RelayState::default()),
        Err(error) => Err(error).context("read Runtime Chat binding state"),
    }
}

fn persist_projection_cursor(
    state: &mut RelayState,
    native_thread_id: &str,
    native_seq: u64,
    terminal_virtual_turn_id: Option<&str>,
) -> Result<(), String> {
    let binding = state
        .bindings
        .iter_mut()
        .find(|binding| binding.native_thread_id == native_thread_id)
        .ok_or_else(|| "The Runtime Chat projection binding is unknown.".to_string())?;
    binding.projected_native_seq = binding.projected_native_seq.max(native_seq);
    if let Some(virtual_turn_id) = terminal_virtual_turn_id {
        let turn = binding.turns.get_mut(virtual_turn_id).ok_or_else(|| {
            "The Runtime Chat terminal projection has no turn binding.".to_string()
        })?;
        turn.terminal_projected = true;
        turn.start_rejected = false;
    }
    Ok(())
}

fn persist_state(path: &Path, state: &RelayState) -> Result<()> {
    state.validate()?;
    #[cfg(test)]
    if take_state_persist_failure(path) {
        bail!("injected Runtime Chat state persistence failure");
    }
    let body = serde_json::to_vec(state).context("encode Runtime Chat binding state")?;
    codewhale_util::utils::write_atomic(path, &body).context("persist Runtime Chat binding state")
}

fn validate_relay_id(value: &str, label: &str) -> Result<()> {
    if value.is_empty()
        || value.len() > MAX_RELAY_ID_BYTES
        || value.contains("..")
        || value.contains("://")
        || !value.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(byte, b'.' | b'_' | b':' | b'@' | b'/' | b'+' | b'~' | b'-')
        })
    {
        bail!("invalid Runtime Chat {label}");
    }
    Ok(())
}

fn validate_operation_key(value: &str) -> Result<()> {
    validate_relay_id(value, "operation key")?;
    if value.len() > MAX_OPERATION_KEY_BYTES {
        bail!("Runtime Chat operation key is too long");
    }
    Ok(())
}

fn validate_virtual_thread_id(value: &str) -> Result<()> {
    if value.len() != 37
        || !value.starts_with("local_thread_")
        || !value[13..]
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
    {
        bail!("invalid Runtime Chat virtual thread id");
    }
    Ok(())
}

fn validate_virtual_turn_id(value: &str) -> Result<()> {
    if value.len() != 35
        || !value.starts_with("local_turn_")
        || !value[11..]
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
    {
        bail!("invalid Runtime Chat virtual turn id");
    }
    Ok(())
}

fn validate_native_record_id(value: &str, label: &str) -> Result<()> {
    if value.len() < 5
        || value.len() > 80
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        bail!("invalid {label}");
    }
    Ok(())
}

fn validate_route_id(value: &str, label: &str) -> Result<()> {
    if !crate::runtime_api::runtime_chat_route_id_is_safe(value) {
        bail!("invalid Runtime Chat {label}");
    }
    Ok(())
}

fn validate_model_id(value: &str) -> Result<()> {
    if !crate::runtime_api::runtime_chat_model_id_is_safe(value) {
        bail!("invalid Runtime Chat model id");
    }
    Ok(())
}

fn validate_fingerprint(value: &str) -> Result<()> {
    if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        bail!("invalid Runtime Chat fingerprint");
    }
    Ok(())
}

fn fingerprint(value: &str) -> String {
    hex_digest(Sha256::digest(value.as_bytes()))
}

fn runtime_chat_request_fingerprint(command: &RuntimeChatPrompt) -> Result<String, String> {
    serde_json::to_value(command)
        .map(|value| canonical_json_value(&value))
        .and_then(|value| serde_json::to_vec(&value))
        .map(|bytes| hex_digest(Sha256::digest(bytes)))
        .map_err(|_| "Runtime Chat could not fingerprint its validated request.".to_string())
}

fn public_validation_error(_error: anyhow::Error) -> String {
    "The Runtime Chat command contains an invalid opaque identity.".to_string()
}

fn sanitized_runtime_error(action: &str, error: &anyhow::Error) -> String {
    let text = error.to_string().to_ascii_lowercase();
    if text.contains("operation_key") || text.contains("operation key") {
        return "The Runtime Chat operation key does not match its original turn.".to_string();
    }
    format!("The isolated Runtime Chat turn could not {action}.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use std::time::Duration;

    fn open_host(root: &Path) -> RuntimeChatRelayHost {
        RuntimeChatRelayHost::open(
            Config::default(),
            Arc::new(PluginRegistry::empty(root)),
            root.to_path_buf(),
            "target_fixture".to_string(),
            "session_fixture".to_string(),
        )
        .expect("open Runtime Chat host")
    }

    fn binding() -> RelayThreadBinding {
        RelayThreadBinding {
            run_id: "run_fixture".to_string(),
            runtime_binding_id: "binding_fixture".to_string(),
            virtual_thread_id: format!("local_thread_{}", "a".repeat(24)),
            native_thread_id: "thr_fixture".to_string(),
            model: "model-1".to_string(),
            model_provider: "custom".to_string(),
            model_provider_id: "local-provider".to_string(),
            first_operation_fingerprint: fingerprint("operation-1"),
            system_prompt_fingerprint: None,
            turns: BTreeMap::from([(
                format!("local_turn_{}", "b".repeat(24)),
                RelayTurnBinding {
                    review_request_fingerprint: None,
                    native_turn_id: "turn_native".to_string(),
                    operation_fingerprint: fingerprint("operation-1"),
                    request_fingerprint: fingerprint("request-1"),
                    terminal_projected: false,
                    start_rejected: false,
                },
            )]),
            projected_native_seq: 0,
        }
    }

    #[test]
    fn persisted_binding_state_rejects_duplicate_or_nonopaque_authority() {
        let one = binding();
        let state = RelayState {
            schema_version: STATE_SCHEMA_VERSION,
            owner_scope_fingerprint: Some(fingerprint("owner")),
            bindings: vec![one.clone()],
        };
        state.validate().unwrap();
        let duplicate = RelayState {
            schema_version: STATE_SCHEMA_VERSION,
            owner_scope_fingerprint: Some(fingerprint("owner")),
            bindings: vec![one.clone(), one],
        };
        assert!(duplicate.validate().is_err());
    }

    #[test]
    fn projection_rewrites_native_ids_to_virtual_chat_ids_and_keeps_route_receipt() {
        let binding = binding();
        let event = RuntimeEventRecord {
            schema_version: 2,
            seq: 9,
            timestamp: Utc::now(),
            thread_id: binding.native_thread_id.clone(),
            turn_id: Some("turn_native".to_string()),
            item_id: None,
            event: "turn.completed".to_string(),
            payload: json!({
                "turn": {
                    "status": "completed",
                    "usage": { "input_tokens": 2, "output_tokens": 3 },
                    "effective_model": "model-1",
                    "effective_provider": "custom",
                    "effective_billing_surface": "provider_byok",
                    "effective_billing_mode": "local",
                }
            }),
        };
        let ProjectionDecision::Project(projected) = project_native_event(&binding, &event) else {
            panic!("terminal event must project");
        };
        assert_eq!(projected.virtual_thread_id, binding.virtual_thread_id);
        assert!(projected.virtual_turn_id.starts_with("local_turn_"));
        assert_eq!(projected.event, "turn.completed");
        assert_eq!(
            projected.source_event_id,
            source_event_id(&binding.native_thread_id, event.seq)
        );
        assert_eq!(projected.source_event_id.len(), 77);
        assert_eq!(projected.payload["turn"]["effective_billing_mode"], "local");
        assert!(!projected.payload.to_string().contains("thr_fixture"));
    }

    #[test]
    fn chat_command_shape_requires_empty_tools_and_exact_chat_modes() {
        let mut prompt = RuntimeChatPrompt {
            structured_review: None,
            account_model_owner: None,
            profile_constitution: None,
            images: Vec::new(),
            max_output_tokens: None,
            command_type: "prompt.request".to_string(),
            run_id: "run_fixture".to_string(),
            turn_id: format!("local_turn_{}", "b".repeat(24)),
            operation_key: "operation-1".to_string(),
            runtime_binding_id: "binding_fixture".to_string(),
            runtime_thread_id: format!("local_thread_{}", "a".repeat(24)),
            prompt: "hello".to_string(),
            system_prompt: None,
            model: "model-1".to_string(),
            model_provider: "custom".to_string(),
            model_provider_id: "local-provider".to_string(),
            reasoning_effort: Some("high".to_string()),
            allowed_tools: Vec::new(),
            mode: "chat".to_string(),
            requested_mode: "chat".to_string(),
            workspace: RuntimeChatWorkspace {
                id: "workspace_fixture".to_string(),
                target_ref: "target_fixture".to_string(),
            },
        };
        prompt.validate_shape().unwrap();
        for reasoning in ["minimal", "ultra"] {
            prompt.reasoning_effort = Some(reasoning.into());
            prompt.validate_shape().unwrap();
        }
        prompt.reasoning_effort = Some("invented-effort".into());
        assert!(prompt.validate_shape().is_err());
        prompt.reasoning_effort = None;
        prompt.allowed_tools.push("bash".to_string());
        assert!(prompt.validate_shape().is_err());
        prompt.allowed_tools.clear();
        prompt.requested_mode = "work".to_string();
        assert!(prompt.validate_shape().is_err());
    }

    #[tokio::test]
    async fn active_participant_rejects_new_and_exact_replay_without_blocking_or_starting() {
        let root = tempfile::tempdir().unwrap();
        let config = {
            let __cw_config_init_0_0 = Some("ollama".to_string());
            let __cw_config_init_0_1 = Some("relay-local:fixture".to_string());
            let mut __cw_config_init_0_value: Config = Config::default();
            __cw_config_init_0_value.provider = __cw_config_init_0_0;
            __cw_config_init_0_value.default_text_model = __cw_config_init_0_1;
            __cw_config_init_0_value
        };
        let host = RuntimeChatRelayHost::open(
            config,
            Arc::new(PluginRegistry::empty(root.path())),
            root.path().to_path_buf(),
            "target_fixture".to_string(),
            "session_fixture".to_string(),
        )
        .unwrap();
        host.bind_account("account_fixture", "target_fixture")
            .unwrap();
        host.authorize_run("run_fixture").unwrap();
        let prompt = RuntimeChatPrompt {
            structured_review: None,
            account_model_owner: None,
            profile_constitution: None,
            images: Vec::new(),
            max_output_tokens: None,
            command_type: "prompt.request".to_string(),
            run_id: "run_fixture".to_string(),
            turn_id: format!("local_turn_{}", "e".repeat(24)),
            operation_key: "operation-gate-fixture".to_string(),
            runtime_binding_id: "binding-gate-fixture".to_string(),
            runtime_thread_id: format!("local_thread_{}", "f".repeat(24)),
            prompt: "hello".to_string(),
            system_prompt: None,
            model: "relay-local:fixture".to_string(),
            model_provider: "ollama".to_string(),
            model_provider_id: "ollama".to_string(),
            reasoning_effort: None,
            allowed_tools: Vec::new(),
            mode: "chat".to_string(),
            requested_mode: "chat".to_string(),
            workspace: RuntimeChatWorkspace {
                id: "workspace_fixture".to_string(),
                target_ref: "target_fixture".to_string(),
            },
        };

        let participant =
            codewhale_engine::client::acquire_remote_control_inference_participant().await;
        let direct_error = host.try_ensure_inference_ownership().unwrap_err();
        assert!(
            direct_error.contains("active local provider work"),
            "{direct_error}"
        );
        for attempt in 0..2 {
            let error = tokio::time::timeout(Duration::from_secs(30), host.apply_prompt(&prompt))
                .await
                .expect("Runtime Chat admission must not deadlock behind the UI-owned writer")
                .unwrap_err();
            assert!(error.contains("active local provider work"), "{error}");
            assert!(
                !host.has_any_unsettled_turns(),
                "rejected attempt {attempt} must not leave a phantom reservation"
            );
        }
        assert_eq!(
            host.native_turn_count_for_binding_for_tests(&prompt.runtime_binding_id)
                .await,
            0,
            "neither the new command nor its exact replay may reach provider-backed native start"
        );
        drop(participant);
        host.try_ensure_inference_ownership().unwrap();
        host.release_inference_ownership_if_settled();
    }

    #[tokio::test]
    async fn recovered_reservation_without_native_turn_settles_after_definitive_start_rejection() {
        let root = tempfile::tempdir().unwrap();
        let host = open_host(root.path());
        host.bind_account("account_fixture", "target_fixture")
            .unwrap();
        host.authorize_run("run_fixture").unwrap();
        let identity = host.config.active_provider_identity().unwrap();
        let provider = identity.provider;
        let model_provider_id = host
            .config
            .active_provider_identity()
            .unwrap()
            .persisted_id()
            .unwrap_or_else(|| provider.as_str())
            .to_string();
        let prompt = RuntimeChatPrompt {
            structured_review: None,
            account_model_owner: None,
            profile_constitution: None,
            images: Vec::new(),
            max_output_tokens: None,
            command_type: "prompt.request".to_string(),
            run_id: "run_fixture".to_string(),
            turn_id: format!("local_turn_{}", "8".repeat(24)),
            operation_key: "operation-crash-window".to_string(),
            runtime_binding_id: "binding-crash-window".to_string(),
            runtime_thread_id: format!("local_thread_{}", "9".repeat(24)),
            prompt: "hello".to_string(),
            system_prompt: None,
            model: host.config.default_model(),
            model_provider: provider.as_str().to_string(),
            model_provider_id,
            reasoning_effort: None,
            allowed_tools: Vec::new(),
            mode: "chat".to_string(),
            requested_mode: "chat".to_string(),
            workspace: RuntimeChatWorkspace {
                id: "workspace_fixture".to_string(),
                target_ref: "target_fixture".to_string(),
            },
        };
        host.install_prompt_replay_for_tests(&prompt, false)
            .await
            .unwrap();
        assert!(host.has_any_unsettled_turns());
        assert_eq!(
            host.native_turn_count_for_binding_for_tests(&prompt.runtime_binding_id)
                .await,
            0
        );

        let error = host.apply_prompt(&prompt).await.unwrap_err();
        assert!(error.contains("could not start"), "{error}");
        assert!(
            !host.has_any_unsettled_turns(),
            "a proven pre-native crash reservation must not hold ownership forever"
        );
        assert!(!host.inference_ownership_is_held_for_tests());
        assert_eq!(
            host.native_turn_count_for_binding_for_tests(&prompt.runtime_binding_id)
                .await,
            0
        );
    }

    #[test]
    fn catalog_is_challenge_bound_active_ready_and_secret_free() {
        let mut config = {
            let __cw_config_init_1_0 = Some("ollama".to_string());
            let __cw_config_init_1_1 =
                Some(codewhale_config::descriptors::defaults::DEFAULT_OLLAMA_MODEL.to_string());
            let mut __cw_config_init_1_value: Config = Config::default();
            __cw_config_init_1_value.provider = __cw_config_init_1_0;
            __cw_config_init_1_value.default_text_model = __cw_config_init_1_1;
            __cw_config_init_1_value
        };
        config.set_legacy_root(Some("must-not-cross".to_string()), None);
        config.set_legacy_root(None, Some("http://127.0.0.1:11434/v1".to_string()));
        let challenge = "c".repeat(32);
        assert!(crate::runtime_api::runtime_chat_relay_catalog(&config, &challenge).is_err());
        config.default_text_model = Some("relay-local:fixture".to_string());
        let catalog = crate::runtime_api::runtime_chat_relay_catalog(&config, &challenge).unwrap();
        assert_eq!(catalog["protocol"], "codewhale.runtime-chat-relay.v1");
        assert_eq!(catalog["challenge"], challenge);
        assert_eq!(catalog["runtime"]["service"], "codewhale-runtime-api");
        assert_eq!(catalog["runtime"]["apiVersion"], "1.0");
        assert_eq!(catalog["runtime"]["capabilities"]["stable_event_ids"], true);
        assert_eq!(catalog["providers"].as_array().unwrap().len(), 1);
        assert_eq!(
            catalog["providers"][0]["models"][0]["imageInput"],
            "unknown"
        );
        assert_eq!(
            catalog["runtime"]["capabilities"]["turn_image_inputs"],
            true
        );
        let serialized = catalog.to_string();
        assert!(!serialized.contains("must-not-cross"));
        assert!(!serialized.contains("127.0.0.1"));
        assert!(!serialized.contains("baseUrl"));
        assert!(!serialized.contains("endpoint"));
    }

    #[test]
    fn interrupt_resolution_is_bound_to_the_current_run() {
        let binding = binding();
        let turn_id = binding.turns.keys().next().unwrap().clone();
        let scope = RuntimeChatControlScope {
            runtime_binding_id: binding.runtime_binding_id.clone(),
            runtime_thread_id: binding.virtual_thread_id.clone(),
        };
        let state = RelayState {
            schema_version: STATE_SCHEMA_VERSION,
            owner_scope_fingerprint: Some(fingerprint("owner")),
            bindings: vec![binding],
        };
        assert!(resolve_interrupt_target(&state, "run_fixture", &scope, &turn_id).is_ok());
        assert!(resolve_interrupt_target(&state, "run_other", &scope, &turn_id).is_err());
    }

    #[test]
    fn scoped_state_is_exclusive_account_bound_and_restart_stable() {
        let root = tempfile::tempdir().unwrap();
        let first_path = scoped_private_dir(root.path(), "target_fixture", "session_fixture");
        let same_path = scoped_private_dir(root.path(), "target_fixture", "session_fixture");
        let other_path = scoped_private_dir(root.path(), "target_fixture", "session_other");
        assert_eq!(first_path, same_path);
        assert_ne!(first_path, other_path);
        assert!(!first_path.to_string_lossy().contains("target_fixture"));

        fs::create_dir_all(&first_path).unwrap();
        let lock_path = first_path.join(SCOPE_LOCK_FILE);
        let first_lock = RelayScopeLock::acquire(&lock_path).unwrap();
        let contended = RelayScopeLock::acquire(&lock_path).unwrap_err();
        assert!(
            contended
                .downcast_ref::<std::io::Error>()
                .is_some_and(codewhale_util::lock::is_contention)
        );
        assert!(
            contended
                .to_string()
                .contains("acquire Runtime Chat owner lock")
        );

        let owner = owner_scope_fingerprint("account_one", "target_fixture", "session_fixture");
        let mut state = RelayState::default();
        bind_owner_scope(&mut state, &owner).unwrap();
        bind_owner_scope(&mut state, &owner).unwrap();
        assert!(
            bind_owner_scope(
                &mut state,
                &owner_scope_fingerprint("account_other", "target_fixture", "session_fixture")
            )
            .is_err()
        );
        state.bindings.push(binding());
        let state_path = first_path.join(STATE_FILE);
        persist_state(&state_path, &state).unwrap();
        assert_eq!(load_state(&state_path).unwrap(), state);
        assert!(
            fs::read_dir(&first_path)
                .unwrap()
                .filter_map(Result::ok)
                .all(|entry| !entry.file_name().to_string_lossy().ends_with(".tmp"))
        );

        drop(first_lock);
        RelayScopeLock::acquire(&lock_path).unwrap();
    }

    #[test]
    fn isolated_chat_prompt_drops_local_project_memory_and_skill_context() {
        let root = tempfile::tempdir().unwrap();
        let config = {
            let __cw_config_init_2_0 = Some("/Users/alice/CANARY_SKILLS".to_string());
            let __cw_config_init_2_1 = Some(vec!["/Users/alice/CANARY_AGENTS.md".to_string()]);
            let __cw_config_init_2_2 = Some("/Users/alice/CANARY_MEMORY.md".to_string());
            let __cw_config_init_2_3 = Some(MemoryConfig {
                enabled: Some(true),
                backend: Some(MemoryBackend::Native),
            });
            let __cw_config_init_2_4 = ContextConfig {
                project_pack: Some(true),
            };
            let mut __cw_config_init_2_value: Config = Config::default();
            __cw_config_init_2_value.skills_dir = __cw_config_init_2_0;
            __cw_config_init_2_value.instructions = __cw_config_init_2_1;
            __cw_config_init_2_value.memory_path = __cw_config_init_2_2;
            __cw_config_init_2_value.memory = __cw_config_init_2_3;
            __cw_config_init_2_value.context = __cw_config_init_2_4;
            __cw_config_init_2_value
        };

        let (execution, workspace) = isolated_chat_execution_config(&config, root.path()).unwrap();
        assert!(workspace.starts_with(root.path()));
        assert_ne!(workspace, PathBuf::from("/Users/alice"));
        assert!(!execution.memory_enabled());
        assert!(execution.instructions_paths().is_empty());
        assert!(!execution.project_context_pack_enabled());
        assert!(execution.skills_dir().starts_with(root.path()));
        assert!(execution.memory_path().starts_with(root.path()));
        assert!(execution.mcp_config_path().starts_with(root.path()));
        assert!(execution.skills_config().scan_codewhale_only());

        let prompt = dedicated_chat_system_prompt(None);
        assert_eq!(prompt, ISOLATED_CHAT_SYSTEM_PROMPT);
        for canary in [
            "CANARY_SKILLS",
            "CANARY_AGENTS",
            "CANARY_MEMORY",
            "/Users/alice",
        ] {
            assert!(!prompt.contains(canary));
        }
        let account_prompt = dedicated_chat_system_prompt(Some("Reply in short paragraphs."));
        assert!(account_prompt.starts_with(ISOLATED_CHAT_SYSTEM_PROMPT));
        assert!(account_prompt.contains("<account_chat_instructions>"));
    }

    #[test]
    fn unsafe_model_ids_are_rejected_and_never_cross_the_catalog() {
        for model in [
            "/Users/alice/private-model",
            "~/.ssh/provider-model",
            "sk-live-secret",
            "../secrets/model",
            "redacted-local-path",
            "alice:hunter2@internal.example:443/model",
            "internal.example:443/model",
            "internal:443/model",
        ] {
            assert!(validate_model_id(model).is_err(), "accepted {model:?}");
            let config = {
                let __cw_config_init_3_0 = Some("ollama".to_string());
                let __cw_config_init_3_1 = Some(model.to_string());
                let mut __cw_config_init_3_value: Config = Config::default();
                __cw_config_init_3_value.provider = __cw_config_init_3_0;
                __cw_config_init_3_value.default_text_model = __cw_config_init_3_1;
                __cw_config_init_3_value
            };
            if let Ok(catalog) =
                crate::runtime_api::runtime_chat_relay_catalog(&config, &"c".repeat(32))
            {
                let ids = catalog["providers"][0]["models"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|entry| entry["id"].as_str())
                    .collect::<Vec<_>>();
                assert!(!ids.contains(&model), "catalog leaked {model:?}");
            }
        }
        validate_model_id("anthropic/claude-sonnet-5").unwrap();

        for provider_id in ["ghp_secret-provider", "hf_secret-provider", "glpat-secret"] {
            assert!(!crate::runtime_api::runtime_chat_route_id_is_safe(
                provider_id
            ));
            let config = {
                let __cw_config_init_4_0 = Some(provider_id.to_string());
                let __cw_config_init_4_1 = Some(codewhale_runtime::config::ProvidersConfig {
                    custom: std::collections::HashMap::from([(
                        provider_id.to_string(),
                        codewhale_runtime::config::ProviderConfig {
                            kind: Some("openai-compatible".to_string()),
                            api_key: Some("fixture-key".to_string()),
                            base_url: Some("https://example.test/v1".to_string()),
                            model: Some("safe-model".to_string()),
                            ..Default::default()
                        },
                    )]),
                    ..Default::default()
                });
                let mut __cw_config_init_4_value: Config = Config::default();
                __cw_config_init_4_value.provider = __cw_config_init_4_0;
                __cw_config_init_4_value.providers = __cw_config_init_4_1;
                __cw_config_init_4_value
            };
            let error = crate::runtime_api::runtime_chat_relay_catalog(&config, &"c".repeat(32))
                .unwrap_err();
            assert!(!error.contains(provider_id));
        }
    }

    #[test]
    fn native_source_event_id_is_stable_across_transport_replay() {
        let first = source_event_id("thr_fixture", 41);
        assert_eq!(first, source_event_id("thr_fixture", 41));
        assert_ne!(first, source_event_id("thr_fixture", 42));
        assert_ne!(first, source_event_id("thr_other", 41));
        assert!(first.starts_with("native_event_"));
        assert!(
            first
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        );
    }

    #[tokio::test]
    async fn failed_state_writes_never_become_in_memory_authority_and_exact_retry_reopens() {
        let root = tempfile::tempdir().unwrap();
        let host = open_host(root.path());

        inject_state_persist_failures(&host.state_path, 1);
        assert!(
            host.bind_account("account_fixture", "target_fixture")
                .is_err()
        );
        assert!(host.state.lock().owner_scope_fingerprint.is_none());
        host.bind_account("account_fixture", "target_fixture")
            .unwrap();

        let mut relay_binding = binding();
        relay_binding.turns.clear();
        inject_state_persist_failures(&host.state_path, 1);
        assert!(host.insert_binding(relay_binding.clone()).await.is_err());
        assert!(host.state.lock().bindings.is_empty());
        host.insert_binding(relay_binding.clone()).await.unwrap();

        let virtual_turn_id = format!("local_turn_{}", "c".repeat(24));
        let operation_fingerprint = fingerprint("operation-state-fault");
        let request_fingerprint = fingerprint("request-state-fault");
        let native_turn_id = reserved_native_turn_id(
            &relay_binding.native_thread_id,
            &relay_binding.runtime_binding_id,
            &virtual_turn_id,
            &operation_fingerprint,
        );
        inject_state_persist_failures(&host.state_path, 1);
        assert!(
            host.reserve_turn(
                &relay_binding.runtime_binding_id,
                &relay_binding.virtual_thread_id,
                &virtual_turn_id,
                &native_turn_id,
                &operation_fingerprint,
                &request_fingerprint,
                None,
            )
            .await
            .is_err()
        );
        assert!(
            !host.state.lock().bindings[0]
                .turns
                .contains_key(&virtual_turn_id)
        );
        host.reserve_turn(
            &relay_binding.runtime_binding_id,
            &relay_binding.virtual_thread_id,
            &virtual_turn_id,
            &native_turn_id,
            &operation_fingerprint,
            &request_fingerprint,
            None,
        )
        .await
        .unwrap();

        inject_state_persist_failures(&host.state_path, 1);
        assert!(
            host.advance_projection_cursor_async(&relay_binding.native_thread_id, 7, None)
                .await
                .is_err()
        );
        assert_eq!(host.state.lock().bindings[0].projected_native_seq, 0);
        host.advance_projection_cursor_async(&relay_binding.native_thread_id, 7, None)
            .await
            .unwrap();

        drop(host);
        let reopened = open_host(root.path());
        let state = reopened.state.lock();
        assert!(state.owner_scope_fingerprint.is_some());
        assert_eq!(state.bindings.len(), 1);
        assert_eq!(state.bindings[0].projected_native_seq, 7);
        assert_eq!(
            state.bindings[0].turns[&virtual_turn_id].native_turn_id,
            native_turn_id
        );
    }

    #[tokio::test]
    async fn conflicting_replay_never_settles_a_live_turn_reservation() {
        let root = tempfile::tempdir().unwrap();
        let host = open_host(root.path());
        host.bind_account("account_fixture", "target_fixture")
            .unwrap();
        let mut relay_binding = binding();
        relay_binding.turns.clear();
        host.insert_binding(relay_binding.clone()).await.unwrap();

        let virtual_turn_id = format!("local_turn_{}", "d".repeat(24));
        let operation_fingerprint = fingerprint("same-operation");
        let original_request = fingerprint("original-request");
        let changed_request = fingerprint("changed-request");
        let native_turn_id = reserved_native_turn_id(
            &relay_binding.native_thread_id,
            &relay_binding.runtime_binding_id,
            &virtual_turn_id,
            &operation_fingerprint,
        );
        assert_eq!(
            host.reserve_turn(
                &relay_binding.runtime_binding_id,
                &relay_binding.virtual_thread_id,
                &virtual_turn_id,
                &native_turn_id,
                &operation_fingerprint,
                &original_request,
                None,
            )
            .await
            .unwrap(),
            TurnReservationDisposition::New
        );
        assert!(
            host.reserve_turn(
                &relay_binding.runtime_binding_id,
                &relay_binding.virtual_thread_id,
                &virtual_turn_id,
                &native_turn_id,
                &operation_fingerprint,
                &changed_request,
                None,
            )
            .await
            .is_err()
        );
        assert!(host.has_any_unsettled_turns());
        assert!(!host.state.lock().bindings[0].turns[&virtual_turn_id].terminal_projected);
    }

    #[tokio::test]
    async fn rejected_start_retry_reopens_the_same_deterministic_reservation() {
        let root = tempfile::tempdir().unwrap();
        let host = open_host(root.path());
        host.bind_account("account_fixture", "target_fixture")
            .unwrap();
        let mut relay_binding = binding();
        relay_binding.turns.clear();
        host.insert_binding(relay_binding.clone()).await.unwrap();

        let virtual_turn_id = format!("local_turn_{}", "e".repeat(24));
        let operation_fingerprint = fingerprint("retry-operation");
        let request_fingerprint = fingerprint("retry-request");
        let native_turn_id = reserved_native_turn_id(
            &relay_binding.native_thread_id,
            &relay_binding.runtime_binding_id,
            &virtual_turn_id,
            &operation_fingerprint,
        );
        assert_eq!(
            host.reserve_turn(
                &relay_binding.runtime_binding_id,
                &relay_binding.virtual_thread_id,
                &virtual_turn_id,
                &native_turn_id,
                &operation_fingerprint,
                &request_fingerprint,
                None,
            )
            .await
            .unwrap(),
            TurnReservationDisposition::New
        );
        host.finish_turn_reservation(
            &relay_binding.runtime_binding_id,
            &relay_binding.virtual_thread_id,
            &virtual_turn_id,
        )
        .await
        .unwrap();
        assert!(!host.has_any_unsettled_turns());
        assert_eq!(
            host.reserve_turn(
                &relay_binding.runtime_binding_id,
                &relay_binding.virtual_thread_id,
                &virtual_turn_id,
                &native_turn_id,
                &operation_fingerprint,
                &request_fingerprint,
                None,
            )
            .await
            .unwrap(),
            TurnReservationDisposition::Reopened
        );
        assert!(host.has_any_unsettled_turns());
    }

    #[tokio::test]
    async fn exact_replay_of_a_projected_terminal_turn_stays_settled() {
        let root = tempfile::tempdir().unwrap();
        let host = open_host(root.path());
        host.bind_account("account_fixture", "target_fixture")
            .unwrap();
        let mut relay_binding = binding();
        relay_binding.turns.clear();
        host.insert_binding(relay_binding.clone()).await.unwrap();

        let virtual_turn_id = format!("local_turn_{}", "f".repeat(24));
        let operation_fingerprint = fingerprint("terminal-replay-operation");
        let request_fingerprint = fingerprint("terminal-replay-request");
        let native_turn_id = reserved_native_turn_id(
            &relay_binding.native_thread_id,
            &relay_binding.runtime_binding_id,
            &virtual_turn_id,
            &operation_fingerprint,
        );
        assert_eq!(
            host.reserve_turn(
                &relay_binding.runtime_binding_id,
                &relay_binding.virtual_thread_id,
                &virtual_turn_id,
                &native_turn_id,
                &operation_fingerprint,
                &request_fingerprint,
                None,
            )
            .await
            .unwrap(),
            TurnReservationDisposition::New
        );
        host.advance_projection_cursor(&relay_binding.native_thread_id, 11, Some(&virtual_turn_id))
            .unwrap();
        assert!(!host.has_any_unsettled_turns());

        assert_eq!(
            host.reserve_turn(
                &relay_binding.runtime_binding_id,
                &relay_binding.virtual_thread_id,
                &virtual_turn_id,
                &native_turn_id,
                &operation_fingerprint,
                &request_fingerprint,
                None,
            )
            .await
            .unwrap(),
            TurnReservationDisposition::ExistingTerminal
        );
        assert!(
            !host.has_any_unsettled_turns(),
            "an idempotent replay of already-projected output cannot reopen provider work"
        );
    }

    #[tokio::test]
    async fn restart_refuses_a_new_run_until_the_durable_old_turn_is_projected() {
        let root = tempfile::tempdir().unwrap();
        {
            let host = open_host(root.path());
            host.bind_account("account_fixture", "target_fixture")
                .unwrap();
            host.insert_binding(binding()).await.unwrap();
            host.authorize_run("run_fixture").unwrap();
            assert!(host.has_unsettled_authorized_turns());
        }

        let reopened = open_host(root.path());
        reopened
            .bind_account("account_fixture", "target_fixture")
            .unwrap();
        assert!(reopened.authorize_run("run_other").is_err());
        reopened.authorize_run("run_fixture").unwrap();
        let relay_binding = reopened.state.lock().bindings[0].clone();
        let virtual_turn_id = relay_binding.turns.keys().next().unwrap().clone();
        reopened
            .mark_projected(
                &relay_binding.native_thread_id,
                9,
                &virtual_turn_id,
                "turn.completed",
            )
            .unwrap();
        assert!(!reopened.has_unsettled_authorized_turns());
        reopened.authorize_run("run_other").unwrap();
    }
    #[test]
    fn runtime_image_relay_hash_preserves_text_and_binds_order() {
        let legacy = json!({"type":"prompt.request","runId":"run_fixture","turnId":format!("local_turn_{}", "b".repeat(24)),"operationKey":"operation-1","runtimeBindingId":"binding_fixture","runtimeThreadId":format!("local_thread_{}", "a".repeat(24)),"prompt":"look","model":"deepseek-v4-flash-vision-exp","modelProvider":"deepseek","modelProviderId":"deepseek","allowedTools":[],"mode":"chat","requestedMode":"chat","workspace":{"id":"workspace_fixture","targetRef":"target_fixture"}});
        let mut command: RuntimeChatPrompt = serde_json::from_value(legacy.clone()).unwrap();
        command.validate_shape().unwrap();
        let expected = hex_digest(Sha256::digest(
            serde_json::to_vec(&canonical_json_value(&legacy)).unwrap(),
        ));
        assert_eq!(
            runtime_chat_request_fingerprint(&command).unwrap(),
            expected
        );
        let mut with_empty = legacy;
        with_empty["images"] = json!([]);
        let empty: RuntimeChatPrompt = serde_json::from_value(with_empty).unwrap();
        assert_eq!(runtime_chat_request_fingerprint(&empty).unwrap(), expected);
        command.images = vec![
            codewhale_engine::image_attach::test_support::runtime_image_fixture(1),
            codewhale_engine::image_attach::test_support::runtime_image_fixture(2),
        ];
        command.validate_shape().unwrap();
        let first = runtime_chat_request_fingerprint(&command).unwrap();
        command.images.reverse();
        assert_ne!(runtime_chat_request_fingerprint(&command).unwrap(), first);
        command.model = "auto".into();
        assert!(command.validate_shape().is_err());
    }

    mod relay_throughput_tests;
}
