use std::cell::Cell;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, ensure};
use codewhale_app_server::runtime_api::{ExternalAgentDiscoveryRow, discover_external_agents};
use codewhale_engine::runtime_threads::manager::{
    RuntimeThreadManager, RuntimeThreadManagerConfig,
};
use codewhale_engine::{external_agents::acp::Control, saved_whales};
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_plugins::PluginRegistry;
use codewhale_runtime::{config::Config, runtime_control::owner_work};
use crossterm::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use futures_util::FutureExt;
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    text::Line,
    widgets::{Paragraph, Widget},
};
use serde_json::{Map, Value, json};
use tokio::task::JoinHandle;

use super::views::{
    ActionHint, ModalKind, ModalView, SurfaceFrame, ViewAction, centered_modal_area,
    render_modal_footer, render_rounded_modal,
};

#[derive(Clone)]
struct OptionRow {
    id: String,
    name: String,
}

enum Page {
    Agents,
    Models {
        agent: String,
        rows: Vec<OptionRow>,
    },
    Saved {
        agent: String,
        model: Option<String>,
    },
}

enum Loaded {
    Agents(Vec<OptionRow>),
    Models {
        agent: String,
        rows: Vec<OptionRow>,
    },
    Saved {
        agent: String,
        model: Option<String>,
    },
}

pub(crate) struct SavedAgentPicker {
    id: String,
    revision: Option<String>,
    previous_agent: Option<String>,
    previous_model: Option<String>,
    agents: Vec<OptionRow>,
    workspace: PathBuf,
    config: Config,
    plugins: Arc<PluginRegistry>,
    locale: Locale,
    page: Page,
    selected: usize,
    pending: Option<JoinHandle<Result<Loaded>>>,
    error: Option<String>,
    hits: Cell<(Rect, usize)>,
    last_click: Option<(usize, Instant)>,
}

fn options_rows(controls: Vec<Control>) -> Vec<OptionRow> {
    controls
        .into_iter()
        .find(|c| c.id == "model" && c.write.is_some() && c.unavailable.is_none())
        .into_iter()
        .flat_map(|c| c.choices)
        .filter(|choice| saved_whales::supports_acp_model_pin(&choice.value))
        .map(|choice| OptionRow {
            id: choice.value,
            name: choice.name,
        })
        .collect()
}

fn agents_rows(agents: Vec<ExternalAgentDiscoveryRow>) -> Vec<OptionRow> {
    agents
        .into_iter()
        .filter(|agent| agent.runnable && agent.transports.iter().any(|t| t == "acp"))
        .map(|agent| OptionRow {
            id: agent.id,
            name: agent.name,
        })
        .collect()
}

fn route_fields(agent: &str, model: &str) -> Map<String, Value> {
    Map::from_iter([
        ("external_agent_id".into(), json!(agent)),
        ("external_agent_transport".into(), json!("acp")),
        ("model".into(), json!((!model.is_empty()).then_some(model))),
        ("model_provider_id".into(), Value::Null),
    ])
}

impl SavedAgentPicker {
    pub(crate) async fn open(
        id: String,
        workspace: PathBuf,
        config: Config,
        plugins: Arc<PluginRegistry>,
        locale: Locale,
    ) -> Result<Self> {
        ensure!(
            saved_whales::valid_id(&id),
            "{}",
            tr(locale, MessageId::SavedAgentIdInvalid)
        );
        let lookup = id.clone();
        let saved = owner_work(move || match saved_whales::get(&lookup) {
            Ok(profile) => Ok(Some(profile)),
            Err(error) if error.is::<saved_whales::Missing>() => Ok(None),
            Err(error) => Err(error),
        })
        .await?;
        ensure!(
            saved.as_ref().is_none_or(|s| s.soul.is_none()),
            "{}",
            tr(locale, MessageId::SavedAgentOwnInstructions)
        );
        let previous_agent = saved
            .as_ref()
            .and_then(|p| p.settings.external_agent_id.clone());
        let previous_model = saved.as_ref().and_then(|p| p.model.clone());
        let pending = tokio::spawn(async {
            Ok(Loaded::Agents(agents_rows(
                discover_external_agents().await,
            )))
        });
        Ok(Self {
            id,
            revision: saved.map(|p| p.revision),
            previous_agent,
            previous_model,
            agents: Vec::new(),
            workspace,
            config,
            plugins,
            locale,
            page: Page::Agents,
            selected: 0,
            pending: Some(pending),
            error: None,
            hits: Cell::new((Rect::default(), 0)),
            last_click: None,
        })
    }

    fn rows(&self) -> &[OptionRow] {
        match &self.page {
            Page::Agents => &self.agents,
            Page::Models { rows, .. } => rows,
            Page::Saved { .. } => &[],
        }
    }

    fn activate(&mut self) -> ViewAction {
        self.hits.set((Rect::default(), 0));
        if self.pending.is_some() {
            return ViewAction::None;
        }
        self.error = None;
        match &self.page {
            Page::Agents => {
                let Some(row) = self.agents.get(self.selected) else {
                    return ViewAction::None;
                };
                let agent = row.id.clone();
                let workspace = self.workspace.clone();
                let config = self.config.clone();
                let locale = self.locale;
                let plugins = Arc::clone(&self.plugins);
                self.pending = Some(tokio::spawn(async move {
                    let cwd = workspace.clone();
                    let (_store, runtime) = owner_work(move || {
                        ensure!(
                            codewhale_runtime::config::is_workspace_trusted(&workspace),
                            "{}",
                            tr(locale, MessageId::SavedAgentTrustNeeded)
                        );
                        let store = tempfile::Builder::new()
                            .prefix("codewhale-acp-options-")
                            .tempdir()?;
                        let mut manager = RuntimeThreadManagerConfig::from_task_data_dir(
                            store.path().join("tasks"),
                        );
                        manager.data_dir = store.path().join("runtime");
                        manager.sessions_dir = Some(store.path().join("sessions"));
                        let runtime = RuntimeThreadManager::open_with_plugin_registry(
                            config, workspace, manager, plugins,
                        )?;
                        Ok((store, runtime))
                    })
                    .await?;
                    let options = runtime
                        .external_agent_options_for_model_with_transport(
                            &agent,
                            &cwd,
                            None,
                            Some("acp"),
                        )
                        .await?;
                    ensure!(
                        options.agent.id == agent,
                        "ACP options refer to another agent"
                    );
                    Ok(Loaded::Models {
                        agent,
                        rows: options_rows(options.controls),
                    })
                }));
            }
            Page::Models { agent, rows } => {
                let Some(row) = rows.get(self.selected) else {
                    return ViewAction::None;
                };
                let id = self.id.clone();
                let revision = self.revision.clone();
                let fields = route_fields(agent, &row.id);
                self.pending = Some(tokio::spawn(async move {
                    let saved =
                        owner_work(move || saved_whales::save(&id, fields, revision.as_deref()))
                            .await?;
                    Ok(Loaded::Saved {
                        agent: saved.settings.external_agent_id.unwrap_or_default(),
                        model: saved.model,
                    })
                }));
            }
            Page::Saved { .. } => return ViewAction::Close,
        }
        ViewAction::Redraw
    }

    fn back(&mut self) -> ViewAction {
        if matches!(self.page, Page::Models { .. }) && self.pending.is_some() {
            return ViewAction::None;
        }
        if let Some(job) = self.pending.take() {
            job.abort();
        }
        self.error = None;
        if let Page::Models { agent, .. } = &self.page {
            self.selected = self
                .agents
                .iter()
                .position(|row| row.id == *agent)
                .unwrap_or(0);
            self.page = Page::Agents;
            ViewAction::Redraw
        } else {
            ViewAction::Close
        }
    }
}

impl Drop for SavedAgentPicker {
    fn drop(&mut self) {
        if let Some(job) = self.pending.take() {
            job.abort();
        }
    }
}

impl ModalView for SavedAgentPicker {
    fn kind(&self) -> ModalKind {
        ModalKind::SavedAgent
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn set_locale(&mut self, locale: Locale) {
        self.locale = locale;
    }
    fn handle_key(&mut self, key: KeyEvent) -> ViewAction {
        self.last_click = None;
        match key.code {
            KeyCode::Esc => self.back(),
            KeyCode::Enter => self.activate(),
            KeyCode::Down | KeyCode::Up if self.pending.is_none() => {
                self.selected = if key.code == KeyCode::Down {
                    (self.selected + 1).min(self.rows().len().saturating_sub(1))
                } else {
                    self.selected.saturating_sub(1)
                };
                ViewAction::Redraw
            }
            _ => ViewAction::None,
        }
    }
    fn handle_mouse(&mut self, event: MouseEvent) -> ViewAction {
        let (rect, start) = self.hits.get();
        if self.pending.is_none()
            && event.kind == MouseEventKind::Down(MouseButton::Left)
            && rect.contains((event.column, event.row).into())
        {
            let index = start + usize::from(event.row - rect.y);
            if index < self.rows().len() {
                self.selected = index;
                let now = Instant::now();
                let previous = self.last_click.replace((index, now));
                if previous.is_some_and(|(prior, time)| {
                    prior == index && now.duration_since(time) <= Duration::from_millis(500)
                }) {
                    self.last_click = None;
                    return self.activate();
                }
                return ViewAction::Redraw;
            }
        }
        ViewAction::None
    }
    fn tick(&mut self) -> ViewAction {
        let Some(job) = self.pending.as_mut() else {
            return ViewAction::None;
        };
        let Some(outcome) = job.now_or_never() else {
            return ViewAction::None;
        };
        self.pending = None;
        self.hits.set((Rect::default(), 0));
        match outcome.map_err(anyhow::Error::from).and_then(|v| v) {
            Ok(Loaded::Agents(agents)) => {
                self.selected = agents
                    .iter()
                    .position(|a| Some(&a.id) == self.previous_agent.as_ref())
                    .unwrap_or(0);
                self.agents = agents;
            }
            Ok(Loaded::Models { agent, mut rows }) => {
                rows.insert(
                    0,
                    OptionRow {
                        id: String::new(),
                        name: tr(self.locale, MessageId::SavedAgentHarnessDefault).into_owned(),
                    },
                );
                self.selected = if self.previous_agent.as_deref() == Some(agent.as_str()) {
                    rows.iter()
                        .position(|r| Some(&r.id) == self.previous_model.as_ref())
                        .unwrap_or(0)
                } else {
                    0
                };
                self.page = Page::Models { agent, rows };
            }
            Ok(Loaded::Saved { agent, model }) => self.page = Page::Saved { agent, model },
            Err(e) => {
                self.error = Some(crate::agent_profiles::display(
                    &codewhale_sanitize::sanitize::sanitize_text(&e.to_string()),
                ))
            }
        }
        ViewAction::Redraw
    }
    fn render(&self, area: Rect, buf: &mut Buffer) {
        let area_modal = centered_modal_area(area, 80, 18, 32, 8);
        let title = format!(
            "{} · {}",
            tr(self.locale, MessageId::SavedAgentTitle),
            self.id
        );
        let (inner, _) = render_rounded_modal(area, area_modal, buf, SurfaceFrame::new(title));
        let label = match self.page {
            Page::Agents => MessageId::SavedAgentReadModels,
            Page::Models { .. } => MessageId::RouterActionSave,
            Page::Saved { .. } => MessageId::SetupActionBack,
        };
        let body = render_modal_footer(
            inner,
            buf,
            &[
                ActionHint::new("↑↓", tr(self.locale, MessageId::PickerActionMove)),
                ActionHint::new("Enter", tr(self.locale, label)),
                ActionHint::new("Esc", tr(self.locale, MessageId::SetupActionBack)),
            ],
        );
        let hint = if let Some(e) = &self.error {
            e.clone()
        } else if self.pending.is_some() {
            "…".to_string()
        } else {
            match &self.page {
                Page::Agents if self.agents.is_empty() => {
                    tr(self.locale, MessageId::SavedAgentNone).into_owned()
                }
                Page::Agents => tr(self.locale, MessageId::SavedAgentProbeHint).into_owned(),
                Page::Models { agent, .. } => format!("{agent} · ACP"),
                Page::Saved { agent, model } => format!(
                    "{} · {} / {}",
                    tr(self.locale, MessageId::ConfigFactSaved),
                    crate::agent_profiles::display(agent),
                    model
                        .as_deref()
                        .map(crate::agent_profiles::display)
                        .unwrap_or_else(
                            || tr(self.locale, MessageId::SavedAgentHarnessDefault).into_owned()
                        )
                ),
            }
        };
        let header = Paragraph::new(hint).wrap(ratatui::widgets::Wrap { trim: true });
        let height = (header.line_count(body.width.max(1)) as u16).min(body.height);
        header.render(Rect { height, ..body }, buf);
        let list = Rect::new(body.x, body.y + height, body.width, body.height - height);
        let start = (self.selected + 1).saturating_sub(usize::from(list.height));
        self.hits.set((list, start));
        let rows = self
            .rows()
            .iter()
            .enumerate()
            .skip(start)
            .take(usize::from(list.height))
            .map(|(idx, row)| {
                let selected = idx == self.selected;
                let label = crate::agent_profiles::display(&row.name);
                let id = crate::agent_profiles::display(&row.id);
                let text = if id.is_empty() || label == id {
                    label
                } else {
                    format!("{label}  {id}")
                };
                Line::styled(
                    format!("{} {text}", if selected { "▸" } else { " " }),
                    if selected {
                        codewhale_tui_kit::menu_style::selected_row_style()
                    } else {
                        Default::default()
                    },
                )
            })
            .collect::<Vec<_>>();
        Paragraph::new(rows).render(list, buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codewhale_engine::external_agents::acp::SessionOffer;

    #[test]
    fn offers_only_writable_models_that_can_be_saved_as_exact_ids() {
        let mut offer = SessionOffer::from_session_result(&json!({
            "models": {
                "currentModelId": "balanced",
                "availableModels": [
                    {"modelId":"balanced","name":"Balanced"},
                    {"modelId":"auto","name":"Auto"},
                    {"modelId":"bad id","name":"Unsupported"}
                ]
            }
        }));
        let rows = options_rows(offer.controls.clone());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "balanced");
        offer.controls[0].write = None;
        assert!(options_rows(offer.controls).is_empty());
    }

    #[test]
    fn profile_edit_saves_the_adapter_and_its_model_without_a_provider_pin() {
        let fields = route_fields("antigravity", "balanced");
        assert_eq!(fields["external_agent_id"], "antigravity");
        assert_eq!(fields["external_agent_transport"], "acp");
        assert_eq!(fields["model"], "balanced");
        assert!(fields["model_provider_id"].is_null());
        assert!(route_fields("devin", "")["model"].is_null());
    }
}
