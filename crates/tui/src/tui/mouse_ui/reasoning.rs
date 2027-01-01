use super::{App, TranscriptSelectionPoint, clear_transcript_selection};

pub(super) fn toggle_reasoning_header(app: &mut App, point: TranscriptSelectionPoint, row: u16) {
    let Some((rendered, 0)) = point.cell_line_at(&app.viewport, row) else {
        return;
    };
    let index = app.original_cell_index_for_rendered(rendered);
    let Some(crate::tui::history::HistoryCell::Thinking { streaming, .. }) =
        app.cell_at_virtual_index(index)
    else {
        return;
    };
    let cache = &app.viewport.transcript_cache;
    if app.viewport.transcript_selection.owner != app.transcript_owner_at_line(point.line_index)
        || cache
            .lines()
            .get(point.line_index)
            .is_none_or(|line| point.column >= line.width())
    {
        return;
    }
    if let Some(intent) =
        cache.reasoning_header_action(rendered, app.transcript_identity_epoch, *streaming)
    {
        crate::tui::transcript::apply_rendered_fold(app, index, intent);
        app.viewport.transcript_click_trace = None;
        clear_transcript_selection(app);
        app.mark_history_updated();
        app.needs_redraw = true;
    }
}
