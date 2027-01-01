use std::borrow::Cow;
use std::collections::HashSet;

use codewhale_engine::keybinding_table::KEYBINDINGS;
use codewhale_engine::tools::todo::TodoStatus;
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_ratatui::{BarFact, BarWords, DockIcon, DockIconKind, Role};

use crate::tui::app::App;
use crate::tui::background_indicator::pending_item_state;
use crate::tui::context_meter::ContextReading;
use crate::tui::shell_key_routing::{ShellBindingId, binding, display_chord};

use super::model::{self, RailPanel};

impl RailPanel {
    pub(crate) fn label(self, locale: Locale) -> Cow<'static, str> {
        let id = match self {
            Self::Tasks => MessageId::ConfigChoiceRailTasks,
            Self::Agents => MessageId::StatusLabelFleet,
            Self::Terminal => MessageId::OneSeaTerminal,
            Self::Files => MessageId::OneSeaFiles,
            Self::Context => MessageId::ConfigChoiceRailContext,
            Self::Git => MessageId::OneSeaGit,
            Self::Price => MessageId::OneSeaCost,
            Self::Background => MessageId::OneSeaJobs,
            Self::Notepad => MessageId::OneSeaNotes,
        };
        tr(locale, id)
    }

    fn shortcut(self) -> Cow<'static, str> {
        let position = match self {
            Self::Tasks => 0,
            Self::Agents => 1,
            Self::Context => 2,
            Self::Files => 3,
            _ => return display_chord(binding(ShellBindingId::ViewCycle).footer_chord),
        };
        KEYBINDINGS
            .iter()
            .find(|entry| entry.description_id == MessageId::KbFocusSidebar)
            .and_then(|entry| entry.chord.split(" / ").nth(position))
            .map(display_chord)
            .unwrap_or_default()
    }
}

pub(super) fn words(locale: Locale) -> BarWords {
    BarWords {
        new_tab: tr(locale, MessageId::OneSeaNewConversation),
        new_short: tr(locale, MessageId::OneSeaNewTab),
        new_hint: tr(locale, MessageId::OneSeaNewTabHint),
        new_key: "/new".into(),
        more: tr(locale, MessageId::OneSeaMoreTabs),
        list: tr(locale, MessageId::HelpSectionSessions),
        list_key: KEYBINDINGS
            .iter()
            .find(|entry| entry.description_id == MessageId::KbSessionPicker)
            .map(|entry| display_chord(entry.chord))
            .unwrap_or_default(),
        switch_hint: tr(locale, MessageId::OneSeaSwitchHint),
        open_hint: tr(locale, MessageId::OneSeaOpenHint),
        top: tr(locale, MessageId::ConfigChoicePlacementTop),
        left: tr(locale, MessageId::OneSeaLeft),
        right: tr(locale, MessageId::OneSeaRight),
        bottom: tr(locale, MessageId::OneSeaBottom),
        drop: tr(locale, MessageId::OneSeaDrop),
        cancel: tr(locale, MessageId::OneSeaCancel),
        ..BarWords::default()
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct FileCounts {
    revision: (u64, usize, usize, usize),
    edited: usize,
    read: usize,
    added: usize,
    deleted: usize,
}

fn file_counts(app: &mut App) -> FileCounts {
    let revision = (
        app.projection_history_version(),
        app.virtual_cell_count(),
        app.tool_details_by_cell.len() + app.active_tool_details.len(),
        app.delegated_writes.values().map(|paths| paths.len()).sum(),
    );
    if let Some(cached) = app.work_surface.file_counts
        && cached.revision == revision
    {
        return cached;
    }
    let activity = model::settled_file_activity(app);
    let mut paths: HashSet<&str> = activity.write.iter().map(String::as_str).collect();
    let mut counts = FileCounts {
        revision,
        read: activity.read.len(),
        ..FileCounts::default()
    };
    for receipt in &activity.mutations {
        paths.extend(receipt.files.iter().map(|file| file.path.as_str()));
        counts.added = counts.added.saturating_add(receipt.added);
        counts.deleted = counts.deleted.saturating_add(receipt.deleted);
    }
    counts.edited = paths.len();
    app.work_surface.file_counts = Some(counts);
    counts
}

fn progress(app: &App) -> Option<(usize, usize)> {
    if let Some(work) = &app.runtime_services.work
        && let Some(counts) = work.try_plan_progress(app.current_session_id.as_deref())
    {
        return Some(counts);
    }
    let todos = app.todos.try_lock().ok()?.snapshot();
    if !todos.items.is_empty() {
        let done = todos
            .items
            .iter()
            .filter(|item| item.status == TodoStatus::Completed)
            .count();
        return Some((done, todos.items.len()));
    }
    let (pending, active, done) = app.plan_state.try_lock().ok()?.counts();
    Some((done, pending + active + done))
}

const NEARLY_FULL: u8 = 80;

fn when_nonzero(count: usize) -> String {
    if count == 0 {
        String::new()
    } else {
        count.to_string()
    }
}

fn panel_fact(app: &App, panel: RailPanel, files: FileCounts) -> BarFact<'static> {
    let kind = panel.kit_panel();
    let mut fact = match panel {
        RailPanel::Tasks => match progress(app) {
            Some((_, 0)) => BarFact::panel(kind, "").summary(app.tr(MessageId::OneSeaNoTasks)),
            Some((done, total)) => BarFact::panel(kind, "").summary(
                app.tr(MessageId::OneSeaTaskProgress)
                    .replace("{done}", &done.to_string())
                    .replace("{total}", &total.to_string()),
            ),
            None => BarFact::panel(kind, "").summary(app.tr(MessageId::PickerActionUnavailable)),
        },
        RailPanel::Agents => {
            let count = model::live_agent_row_count(app);
            BarFact::panel(kind, when_nonzero(count)).summary(
                app.tr(MessageId::OneSeaFleetActive)
                    .replace("{count}", &count.to_string()),
            )
        }
        RailPanel::Terminal => {
            let count = super::terminal::live_count(app);
            BarFact::panel(kind, when_nonzero(count)).summary(
                app.tr(MessageId::OneSeaTerminals)
                    .replace("{count}", &count.to_string()),
            )
        }
        RailPanel::Files => BarFact::panel(kind, "").summary(format!(
            "{} {} · {} {}",
            app.tr(MessageId::FileActivityEditedLabel),
            files.edited,
            app.tr(MessageId::FileActivityReadLabel),
            files.read
        )),
        RailPanel::Context => match ContextReading::from_app(app) {
            Some(reading) if reading.window > 0 => {
                let short = if reading.used == 0 {
                    String::new()
                } else {
                    reading.short()
                };
                BarFact::panel(kind, short)
                    .role(if reading.percent >= NEARLY_FULL {
                        Role::Attention
                    } else {
                        Role::Foreground
                    })
                    .longer(reading.longer(&panel.label(app.ui_locale)))
                    .steady()
                    .icon(
                        DockIcon::new(DockIconKind::Context)
                            .fill(reading.used as f32 / reading.window as f32),
                    )
                    .summary(reading.summary(app))
            }
            _ => BarFact::panel(kind, "").summary(app.tr(MessageId::ApprovalCategoryUnknown)),
        },
        RailPanel::Git => BarFact::panel(kind, "").summary(format!(
            "{} +{} -{}",
            app.tr(MessageId::OneSeaSessionEdits),
            files.added,
            files.deleted
        )),
        RailPanel::Price => BarFact::panel(kind, "").summary(format!(
            "{} {}",
            app.tr(MessageId::StatusLabelSessionCost),
            app.session_cost_label()
        )),
        RailPanel::Background => {
            let count = app
                .task_panel
                .iter()
                .filter(|entry| pending_item_state(entry).is_some())
                .count();
            BarFact::panel(kind, when_nonzero(count)).summary(
                app.tr(MessageId::OneSeaLiveJobs)
                    .replace("{count}", &count.to_string()),
            )
        }
        RailPanel::Notepad => {
            let count = app.workspace_notes.len();
            BarFact::panel(kind, "").rare(count == 0).summary(
                app.tr(MessageId::OneSeaFolderNotes)
                    .replace("{count}", &count.to_string()),
            )
        }
    };
    fact.name = panel.label(app.ui_locale);
    fact.shortcut = panel.shortcut();
    fact
}

pub(super) fn facts(app: &mut App) -> Vec<BarFact<'static>> {
    let files = file_counts(app);
    let mut facts = Vec::with_capacity(RailPanel::ORDER.len() + 1);
    facts.extend(RailPanel::ORDER.map(|panel| panel_fact(app, panel, files)));
    if let Some(thread) = &app.cloud_thread {
        if let Some(model) = thread.model() {
            let name = app.tr(MessageId::ModelPickerColumnModel);
            facts.push(
                BarFact::new("model", name, model.to_owned())
                    .strong()
                    .keep(9)
                    .summary(thread.header(app).1),
            );
        }
        return facts;
    }
    let (provider, model) = app.effective_route_identity_display();
    let model =
        if model.is_empty() || (app.onboarding_needs_api_key && app.external_agent.is_none()) {
            app.tr(MessageId::InfoLineNotConnected).into_owned()
        } else {
            model
        };
    let kind = app.effective_route_display().0;
    let id = if app.external_agent.is_some() || kind == codewhale_config::ProviderKind::Custom {
        "custom"
    } else {
        kind.as_str()
    };
    let logo = crate::tui::graphics::provider_logo(id, &provider, 2, 1);
    let name = app.tr(MessageId::ModelPickerColumnModel);
    let agent_has_model = app
        .external_agent
        .as_ref()
        .is_some_and(|agent| agent.model.is_some());
    let fact = if agent_has_model {
        BarFact::new("model", name, provider.clone())
            .strong()
            .and(format!("· {model}"), Role::Muted)
    } else {
        BarFact::new("model", name, model).strong()
    };
    facts.push(fact.logo(logo).keep(9).summary(provider).shortcut("/model"));
    facts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::app::{TaskPanelEntry, TaskPanelEntryKind, ToolDetailRecord};
    use crate::tui::history::{
        FileMutationReceipt, HistoryCell, PatchSummaryCell, ToolCell, ToolStatus,
    };
    use crate::tui::test_support::{test_app_with_options, test_tui_options};

    fn app() -> App {
        let mut app = test_app_with_options(test_tui_options("."));
        app.workspace_notes.clear();
        app.onboarding_needs_api_key = false;
        app.current_session_id = Some("bar-test".to_string());
        app
    }

    #[test]
    fn dock_order_has_localized_names_and_no_hotbar_chords() {
        let mut app = app();
        let items = facts(&mut app);
        assert_eq!(items.len(), 10);
        for (index, panel) in RailPanel::ORDER.into_iter().enumerate() {
            let fact = &items[index];
            assert_eq!(fact.name, panel.kit_panel().label());
            assert_eq!(
                fact.icon.as_ref().unwrap().kind(),
                DockIconKind::PANEL_ORDER[index]
            );
            assert_eq!(
                fact.rare,
                matches!(panel, RailPanel::Background | RailPanel::Notepad)
            );
            assert!(!fact.summary.is_empty());
            let key = match panel {
                RailPanel::Tasks => "Alt+!",
                RailPanel::Agents => "Alt+@",
                RailPanel::Context => "Alt+#",
                RailPanel::Files => "Alt+$",
                _ => "Ctrl+]",
            };
            assert_eq!(fact.shortcut, display_chord(key));
        }
        for item in &items[..9] {
            assert_eq!(item.parts.len(), 1, "{}", item.id);
            assert_eq!(item.parts[0].0, "", "{} has nothing to say", item.id);
        }
        assert!(items[9].strong);
        assert!(items[9].logo.is_some());
        assert_eq!(items[9].id, "model");
        assert_eq!(
            items[9].parts[0].0,
            app.effective_route_identity_display().1
        );
        assert_eq!(items[9].summary, app.effective_route_identity_display().0);
        app.onboarding_needs_api_key = true;
        let offline = facts(&mut app);
        assert_eq!(
            offline[9].parts[0].0,
            app.tr(MessageId::InfoLineNotConnected)
        );
        assert!(offline[9].logo.is_some());
        app.ui_locale = Locale::Ja;
        assert_eq!(facts(&mut app)[2].name, "ターミナル");
        assert_eq!(words(app.ui_locale).left, "左");
    }

    #[test]
    fn live_facts_ignore_finished_jobs_and_preserve_panel_selection() {
        let mut app = app();
        {
            let mut todos = app.todos.try_lock().unwrap();
            todos.add("done".into(), TodoStatus::Completed);
            todos.add("next".into(), TodoStatus::InProgress);
            todos.add("later".into(), TodoStatus::Pending);
        }
        app.agent_progress.insert("helper".into(), "reading".into());
        for (kind, status) in [
            (TaskPanelEntryKind::Shell, "running"),
            (TaskPanelEntryKind::Background, "queued"),
            (TaskPanelEntryKind::Shell, "completed"),
        ] {
            app.task_panel.push(TaskPanelEntry {
                id: status.to_string(),
                status: status.to_string(),
                prompt_summary: String::new(),
                duration_ms: None,
                kind,
                stale: false,
                elapsed_since_output_ms: None,
                owner_agent_id: None,
                owner_agent_name: None,
                current_tool: None,
                role: None,
                files_touched: 0,
                exit_code: None,
            });
        }
        app.workspace_notes = vec!["A".into(), "B".into()];
        app.work_surface.panel = RailPanel::Notepad;
        super::super::views::notepad_rows(&mut app);
        let first = app.work_surface.latest_rows[0].id.clone();
        app.work_surface.selected = Some(first.clone());
        app.work_surface.opened = Some(first.clone());
        let items = facts(&mut app);
        assert_eq!(items[0].parts[0].0, "");
        assert!(items[0].summary.contains('1') && items[0].summary.contains('3'));
        assert_eq!(items[1].parts[0].0, "1");
        assert_eq!(items[7].parts[0].0, "2");
        assert_eq!(items[8].parts[0].0, "");
        assert!(!items[8].rare);
        assert!(items[8].summary.contains('2'));
        assert_eq!(app.work_surface.panel, RailPanel::Notepad);
        assert_eq!(app.work_surface.latest_rows.len(), 2);
        assert_eq!(app.work_surface.latest_rows[0].id, first);
        assert_eq!(app.work_surface.selected.as_ref(), Some(&first));
        assert_eq!(app.work_surface.opened.as_ref(), Some(&first));
        app.task_panel.clear();
        app.workspace_notes.clear();
        app.onboarding_needs_api_key = false;
        let items = facts(&mut app);
        assert_eq!(items[7].parts[0].0, "");
        assert!(items[8].summary.contains('0'));
    }

    #[test]
    fn context_and_cost_match_session_readings() {
        let mut app = app();
        app.last_billed_input_tokens = Some(250_000);
        let (_, _, percent) = crate::tui::ui::context_usage_snapshot(&app).unwrap();
        assert!(percent > 0.);
        let items = facts(&mut app);
        assert_eq!(items[4].parts[0].0, format!("{percent:.0}%"));
        assert!(items[4].summary.contains(&format!("{percent:.0}%")));
        assert_eq!(
            items[4].icon.as_ref().unwrap().fill_level(),
            Some((percent / 100.) as f32)
        );
        assert!(items[6].summary.contains(&app.session_cost_label()));
        app.session.session_cost = 1.25;
        let spent = facts(&mut app);
        assert_eq!(spent[6].parts[0].0, "");
        assert!(spent[6].summary.contains(&app.session_cost_label()));
    }

    #[test]
    fn the_context_number_is_always_in_the_bar_and_warns_when_nearly_full() {
        let mut app = app();
        app.last_billed_input_tokens = Some(250_000);
        let (_, max, _) = crate::tui::ui::context_usage_snapshot(&app).unwrap();
        for (percent, shown, role) in [
            (10, "10%", Role::Foreground),
            (79, "79%", Role::Foreground),
            (80, "80%", Role::Attention),
            (96, "96%", Role::Attention),
        ] {
            app.last_billed_input_tokens =
                Some((f64::from(max) * f64::from(percent) / 100.) as u32);
            let items = facts(&mut app);
            assert_eq!(items[4].parts[0].0, shown);
            assert_eq!(items[4].parts[0].1, role);
        }
    }

    #[test]
    fn file_counts_refresh_without_recounting_delegated_paths_or_patch_receipts() {
        let mut app = app();
        assert_eq!(facts(&mut app)[3].parts[0].0, "");
        let result = codewhale_engine::tools::spec::ToolResult::success("ok").with_metadata(
            serde_json::json!({"mutation": {
                "diff":"--- a/lib.rs\n+++ b/lib.rs\n@@ -1 +1,2 @@\n-old\n+new\n+next\n",
                "files": [{"path":"lib.rs","outcome":"updated"}]
            }}),
        );
        let receipt = FileMutationReceipt::from_success(&app.workspace, &result).unwrap();
        for _ in 0..2 {
            let index = app.history.len();
            app.add_message(HistoryCell::Tool(ToolCell::PatchSummary(
                PatchSummaryCell {
                    path: "lib.rs".to_owned(),
                    summary: "ok".to_owned(),
                    status: ToolStatus::Success,
                    error: None,
                    receipt: Some(receipt.clone()),
                },
            )));
            app.tool_details_by_cell.insert(
                index,
                ToolDetailRecord {
                    tool_id: "patch".to_owned(),
                    tool_name: "File".to_owned(),
                    input: serde_json::json!({"action":"patch"}),
                    output: Some("ok".to_owned()),
                },
            );
        }
        let items = facts(&mut app);
        assert_eq!(items[3].parts[0].0, "");
        assert!(items[3].summary.contains('1'), "{}", items[3].summary);
        assert_eq!(items[5].parts[0].0, "");
        assert!(items[5].summary.ends_with("+2 -1"), "{}", items[5].summary);
        app.delegated_writes.insert(
            ("bar-test".into(), 1),
            ["lib.rs".into(), "new.rs".into()].into(),
        );
        assert!(facts(&mut app)[3].summary.contains('2'));
    }
}
