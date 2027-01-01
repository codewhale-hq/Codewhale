//! Consolidated harness for plain `#[test]`/`#[tokio::test]` acceptance suites.
//!
//! See `crates/tui/tests/README.md` for why this exists: 17 small integration
//! binaries each re-linked the full `codewhale-tui` graph — one harness keeps the
//! same test names (`integration::adaptive_evidence_acceptance::...`) so
//! `cargo test -p codewhale-tui adaptive_evidence_acceptance` still filters.

#[path = "../support/binary.rs"]
mod binary;

#[path = "../support/llm_client.rs"]
mod llm_client;
#[cfg(unix)]
#[path = "../support/qa_harness/mod.rs"]
mod qa_harness;
// The legacy text tool-call parser lives in codewhale-core now; keep the
// `crate::tool_parser` path the suites use.
use codewhale_core::tool_parser;

mod adaptive_evidence_acceptance;
#[cfg(unix)]
mod auto_review_acceptance;
mod coordination_acceptance;
mod creator_exec;
mod diagnostic_read_only;
mod dotenv_authority;
mod eval_harness;
#[cfg(unix)]
mod exec_ephemeral;
mod exec_exit_semantics;
mod exec_prompt_input;
mod exec_stream_drop_acceptance;
mod exec_turn_usage;
mod integration_mock_llm;
mod issue_report_acceptance;
mod lifecycle_outbox_exec;
mod palette_audit;
mod plugin_trust_cli;
mod plugins_dsh_tests;
mod plugins_provider_tests;
mod plugins_skill_tests;
mod protocol_recovery;
mod reasoning_content_replayed_after_tool_call;
mod shell_denial_acceptance;
mod skill_cli;
mod telemetry_contract;
mod telemetry_counters;
#[cfg(unix)]
mod tool_policy_acceptance;
mod verifiers_harness_contract;
mod workflow_tool_stream_acceptance;
