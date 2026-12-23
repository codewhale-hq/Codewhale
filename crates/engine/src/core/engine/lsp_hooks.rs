//! Post-edit LSP diagnostics hooks for engine tool execution.
//!
//! The turn loop only needs to ask "did a successful edit produce diagnostics?"
//! This module owns the tool-input path extraction and the synthetic diagnostic
//! message injection so the top-level engine module stays focused on session
//! orchestration.

use std::path::PathBuf;

use codewhale_tools::patch_preflight::preflight_apply_patch;

use super::*;

/// #136: derive the file path(s) edited by a tool call. Returns the empty
/// vec for tools that don't modify files. We intentionally only handle the
/// three known edit tools — adding more (e.g. specialized refactor tools)
/// is a one-line change here.
pub(super) fn edited_paths_for_tool(tool_name: &str, input: &serde_json::Value) -> Vec<PathBuf> {
    if super::turn_loop::is_file_dry_run(tool_name, input) {
        return Vec::new();
    }
    let semantic = codewhale_execpolicy::canonical_action::canonical_action_alias(tool_name, input);
    match semantic {
        "edit_file" | "write_file" => {
            if let Some(path) = input.get("path").and_then(|v| v.as_str()) {
                vec![PathBuf::from(path)]
            } else {
                Vec::new()
            }
        }
        // A section that deletes its file (`+++ /dev/null`) leaves nothing
        // to diagnose, so only files that still exist afterwards are listed.
        "apply_patch" => preflight_apply_patch(input)
            .map(|preflight| {
                preflight
                    .touched_files
                    .into_iter()
                    .filter(|path| !preflight.deletes.contains(path))
                    .map(PathBuf::from)
                    .collect()
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

impl Engine {
    /// #136: post-edit hook. Inspects the name + input of every edit made by
    /// one tool call, derives the edited file paths, and asks the LSP manager
    /// for their diagnostics together. The rendered blocks are queued in
    /// `pending_lsp_blocks` and flushed to the session message stream just
    /// before the next API request. Failure is silent by design — a
    /// missing/crashing LSP server must never block the agent.
    pub(super) async fn run_post_edit_lsp_hook(&mut self, edits: &[(&str, &serde_json::Value)]) {
        if edits.is_empty() || !self.lsp_manager.config().enabled {
            return;
        }
        let paths: Vec<PathBuf> = edits
            .iter()
            .flat_map(|(tool_name, tool_input)| edited_paths_for_tool(tool_name, tool_input))
            .map(|path| self.session.workspace.join(path))
            .collect();
        // Use a short edit-sequence based on the existing turn counter so
        // log output stays correlated even though we do not currently
        // batch by sequence.
        let seq = self.turn_counter;
        let blocks = self.lsp_manager.diagnostics_for_files(&paths, seq).await;
        let found: usize = blocks.iter().map(|block| block.items.len()).sum();
        let files = blocks.len();
        self.pending_lsp_blocks.extend(blocks);
        for notice in self.lsp_manager.take_refusal_notices() {
            let _ = self.send_event(Event::status(notice)).await;
        }
        if found > 0 {
            let _ = self
                .send_event(Event::LspRepairUpdate {
                    diagnostics_found: found,
                    files,
                    injected: false,
                })
                .await;
        }
    }

    /// Drain `pending_lsp_blocks` into a single synthetic user message so the
    /// model sees the diagnostics on its next request. Skips when nothing is
    /// pending. The message uses the standard `text` content block shape
    /// (the same shape as the post-tool steer messages) so we don't need to
    /// invent a new envelope.
    pub(super) async fn flush_pending_lsp_diagnostics(&mut self) {
        if self.pending_lsp_blocks.is_empty() {
            return;
        }
        let blocks = std::mem::take(&mut self.pending_lsp_blocks);
        let found: usize = blocks.iter().map(|b| b.items.len()).sum();
        let files = blocks.len();
        let rendered = codewhale_lsp::render_blocks(&blocks);
        if rendered.is_empty() {
            return;
        }
        self.add_session_message(self.runtime_text_message_with_turn_metadata(
            rendered,
            crate::core::ops::UserInputProvenance::Runtime,
        ))
        .await;
        let _ = self
            .send_event(Event::LspRepairUpdate {
                diagnostics_found: found,
                files,
                injected: true,
            })
            .await;
    }
}

#[cfg(test)]
mod primitive_name_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn lowercase_file_dry_runs_do_not_trigger_edit_diagnostics() {
        for name in ["write", "edit"] {
            let mut input = json!({"path": "src/lib.rs", "dry_run": true});
            assert!(edited_paths_for_tool(name, &input).is_empty());
            input["dry_run"] = json!(false);
            assert_eq!(
                edited_paths_for_tool(name, &input),
                vec![PathBuf::from("src/lib.rs")]
            );
        }
    }

    #[test]
    fn lowercase_file_mutations_reach_the_lsp_hook() {
        for name in ["write", "edit", "write_file", "edit_file"] {
            assert_eq!(
                edited_paths_for_tool(name, &json!({"path": "src/lib.rs"})),
                vec![PathBuf::from("src/lib.rs")]
            );
        }
    }
}
