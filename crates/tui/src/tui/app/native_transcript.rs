use super::{
    App, CompletedAssistantOutputReceipt, HistoryCell, SessionContextReference, ToolDetailRecord,
    TranscriptFold,
};
use codewhale_models::Message;
use std::collections::{HashMap, HashSet};
use std::mem::swap;
use std::sync::{Arc, Weak};
use std::time::Duration;

#[derive(Default)]
pub(crate) struct NativeTranscript {
    history: Vec<HistoryCell>,
    session_id: Option<String>,
    messages: Weak<Vec<Message>>,
    completed: Vec<CompletedAssistantOutputReceipt>,
    tools: HashMap<String, usize>,
    details: HashMap<usize, ToolDetailRecord>,
    rewrites: HashMap<usize, String>,
    references: HashMap<usize, Vec<SessionContextReference>>,
    subagents: HashMap<String, usize>,
    fanout: Option<usize>,
    collapsed: HashSet<usize>,
    folds: HashMap<usize, TranscriptFold>,
    expanded: HashSet<usize>,
    durations: HashMap<usize, Duration>,
}

impl NativeTranscript {
    pub(crate) fn park(app: &mut App) -> Box<Self> {
        let mut transcript = Box::new(Self {
            session_id: app.current_session_id.clone(),
            messages: Arc::downgrade(&app.api_messages),
            ..Self::default()
        });
        transcript.exchange(app);
        transcript
    }

    pub(crate) fn restore(app: &mut App, saved: Option<Box<Self>>) {
        if let Some(mut transcript) = saved
            && transcript.session_id == app.current_session_id
            && transcript
                .messages
                .ptr_eq(&Arc::downgrade(&app.api_messages))
        {
            transcript.exchange(app);
            return;
        }
        Self::default().exchange(app);
        let messages = Arc::clone(&app.api_messages);
        let mut by_message = HashMap::new();
        for (index, message) in messages.iter().enumerate() {
            let mut cells = crate::tui::history::history_cells_from_message_in_workspace(
                message,
                &messages,
                &app.workspace,
                app.ui_locale,
            );
            for (offset, cell) in cells.iter_mut().enumerate() {
                if let HistoryCell::User { content } = cell {
                    by_message
                        .entry(index)
                        .or_insert(app.history.len() + offset);
                    if app
                        .session_context_references
                        .iter()
                        .any(|record| record.message_index == index)
                    {
                        *content = crate::tui::ui::compact_user_context_display(content);
                    }
                }
            }
            app.extend_restored_history(message, cells);
        }
        let references = app.session_context_references.clone();
        app.sync_context_references_from_session(&references, &by_message);
        app.scroll_to_bottom();
    }

    fn exchange(&mut self, app: &mut App) {
        app.flush_active_cell();
        swap(&mut self.history, &mut app.history);
        swap(&mut self.completed, &mut app.completed_assistant_outputs);
        swap(&mut self.tools, &mut app.tool_cells);
        swap(&mut self.details, &mut app.tool_details_by_cell);
        swap(&mut self.rewrites, &mut app.submit_rewrites_by_cell);
        swap(&mut self.references, &mut app.context_references_by_cell);
        swap(&mut self.subagents, &mut app.subagent_card_index);
        swap(&mut self.fanout, &mut app.last_fanout_card_index);
        swap(&mut self.collapsed, &mut app.collapsed_cells);
        swap(&mut self.folds, &mut app.cell_folds);
        swap(&mut self.expanded, &mut app.expanded_tool_runs);
        swap(&mut self.durations, &mut app.turn_work_durations);
        app.streaming_message_index = None;
        app.streaming_thinking_active_entry = None;
        app.pending_thinking_translation_cells.clear();
        app.active_turn_user_index = None;
        app.collapsed_cell_map.clear();
        app.history_revisions.clear();
        app.transcript_identity_epoch = app.transcript_identity_epoch.wrapping_add(1);
        app.turn_durations_revision = app.turn_durations_revision.wrapping_add(1);
        app.view_stack.remove_owned_evidence_pagers();
        app.viewport.transcript_selection.clear();
        app.mark_history_updated();
        app.scroll_to_bottom();
    }
}
