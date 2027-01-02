use super::SearchConsentRequest;
use crate::tui::app::{App, StatusToastLevel};
use crate::tui::views::setup_window::{
    SetupHits, SetupRow, SetupSearch, SetupText, SetupWindow, Tone,
};
use crate::tui::views::{ActionHint, ModalKind, ModalView, ViewAction, ViewEvent};
use codewhale_config::route::{RouteRequest, RouteResolver};
use codewhale_engine::client::ProviderNativeSearchClient;
use codewhale_engine::core::engine::EngineHandle;
use codewhale_engine::core::ops::Op;
use codewhale_localization::{Locale, MessageId, tr};
use codewhale_net::network_policy::{Decision, NetworkPolicy};
use codewhale_runtime::config::{
    Config, SEARCH_PROVIDER_ANY, SearchProvider, SearchProviderSource, SearchSetupEntry,
    SearchThirdParty,
};
use codewhale_runtime::config_persistence as persistence;
use codewhale_runtime::features::Feature;
use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
};
use std::cell::RefCell;
use tokio::sync::oneshot;

#[derive(Clone, Debug)]
pub enum Action {
    Image(&'static str),
    Web(Option<SearchProvider>, bool),
    Pick(String),
    Setup(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Browse,
    Details,
    Test,
    Image,
}

#[derive(Clone, Copy)]
enum OptionKind {
    Session,
    Save,
    Setup,
    Choose,
    Test,
    Image,
    Cancel,
    Confirm,
}

pub(crate) struct SearchPicker {
    locale: Locale,
    rows: Vec<SearchSetupEntry>,
    chosen: String,
    active: String,
    image: String,
    filter: String,
    selected: usize,
    option: usize,
    step: Step,
    pending: Option<Vec<String>>,
    hits: RefCell<SetupHits>,
    test_config: Option<Box<Config>>,
    checking: Option<oneshot::Receiver<Result<usize, String>>>,
    result: Option<(Tone, String)>,
    native_first: bool,
    automatic: SearchProvider,
    third_party: SearchThirdParty,
    restricted: bool,
    web_enabled: bool,
}

pub(super) fn label(locale: Locale, access: &str) -> String {
    tr(
        locale,
        match access {
            "model" => MessageId::ConfigSectionModel,
            "keyed" => MessageId::SearchProviderKeyed,
            "self-hosted" => MessageId::SearchProviderHosted,
            _ => MessageId::SearchProviderKeyless,
        },
    )
    .into_owned()
}

fn model_search(app: &App, config: &Config) -> Option<&'static str> {
    if app.offline_mode
        || app.onboarding_needs_api_key
        || app.cloud_thread.is_some()
        || app.external_agent.is_some()
        || !config.features().enabled(Feature::WebSearch)
    {
        return None;
    }
    let (provider, model, endpoint) = if let Some(turn) = &app.active_turn {
        let route = turn.route.as_ref()?;
        let receipt = route.receipt.as_ref()?;
        (
            receipt.provider(),
            receipt.wire_model(),
            route.base_url.as_str(),
        )
    } else if app.auto_model || app.pending_turn_route.is_some() {
        return None;
    } else {
        (
            app.api_provider,
            app.model.as_str(),
            app.active_route_base_url.as_str(),
        )
    };
    if endpoint.is_empty()
        || model.is_empty()
        || !ProviderNativeSearchClient::supports_provider(provider)
    {
        return None;
    }
    if let Some(network) = config.network.clone() {
        let url = url::Url::parse(endpoint).ok()?;
        if NetworkPolicy::from(network).decide(url.host_str()?) != Decision::Allow {
            return None;
        }
    }
    let route = RouteResolver::bundled()
        .resolve(&RouteRequest {
            explicit_provider: Some(provider),
            model_selector: Some(model.to_owned().into()),
            base_url_override: Some(endpoint.to_owned()),
            ..Default::default()
        })
        .ok()?;
    route
        .capabilities()
        .server_side_web_search
        .is_supported()
        .then(|| provider.provider().display_name())
}

fn route_name(
    locale: Locale,
    config: &Config,
    native: Option<&str>,
    third_party: SearchThirdParty,
) -> String {
    if let Some(name) = native.filter(|_| config.search_native() != Some(false)) {
        format!("{} · {name}", tr(locale, MessageId::ConfigSectionModel))
    } else if third_party == SearchThirdParty::Off
        && !config
            .search_setup_catalog()
            .iter()
            .any(|row| row.id == config.search_provider().as_str() && row.access == "self-hosted")
    {
        tr(locale, MessageId::ConfigValueOff).into_owned()
    } else {
        config.search_provider().display_name().to_owned()
    }
}

pub(crate) async fn open(app: &mut App, config: &Config, filter: &str) {
    let path = app.config_path.clone();
    let session = app.search_override(config);
    let mut current = config.clone();
    #[cfg(test)]
    let ticket = crate::test_support::env_scope_ticket();
    let Ok((current, saved, image, third_party)) = tokio::task::spawn_blocking(move || {
        #[cfg(test)]
        let _membership = crate::test_support::join_env_scope(ticket);
        let saved = persistence::config_toml_path(path.as_deref())
            .ok()
            .and_then(|path| codewhale_runtime::config::read_persisted_search_choice(&path).ok());
        let image = current.live_image_search_provider();
        let third_party = current
            .live_search_third_party_resolution(path.as_deref())
            .value;
        if !current.saved_search_provider_is_outranked()
            && let Some(provider) = session.or_else(|| saved.map(|choice| choice.provider))
        {
            current.select_search_provider(provider);
        }
        (
            current,
            saved.and_then(|choice| choice.provider),
            image,
            third_party,
        )
    })
    .await
    else {
        app.show_command_result(
            app.tr(MessageId::CloudBusy).into_owned(),
            StatusToastLevel::Error,
        );
        return;
    };
    let mut view = SearchPicker::for_route(
        &current,
        app.ui_locale,
        filter,
        None,
        model_search(app, &current),
        third_party,
        session.is_some(),
    );
    view.image = image.unwrap_or_else(|| "duckduckgo_images".into());
    view.active.push_str(&format!(
        " · {} {}",
        app.tr(MessageId::ConfigScopeSaved),
        saved.map_or("any", SearchProvider::as_str)
    ));
    if third_party != SearchThirdParty::Off {
        view.test_config = Some(Box::new(current));
    }
    app.view_stack.push(view);
}

pub(crate) async fn apply(
    app: &mut App,
    config: &mut Config,
    engine: &EngineHandle,
    action: Action,
) {
    match action {
        Action::Setup(url) => {
            if config
                .search_setup_catalog()
                .iter()
                .any(|row| row.setup_url.as_ref() == Some(&url))
                && let Err(error) = codewhale_runtime::browser::open_url(&url)
            {
                app.show_command_result(error.to_string(), StatusToastLevel::Error);
            }
        }
        Action::Image(id) => {
            let Some(row) = config
                .image_search_setup_catalog()
                .into_iter()
                .find(|row| row.id == id && row.editable)
            else {
                app.show_command_result(
                    app.tr(MessageId::SearchProviderLocked).into_owned(),
                    StatusToastLevel::Warning,
                );
                return;
            };
            if !row.ready {
                app.show_command_result(row.reason, StatusToastLevel::Warning);
                return;
            }
            let path = app.config_path.clone();
            #[cfg(test)]
            let ticket = crate::test_support::env_scope_ticket();
            let result = tokio::task::spawn_blocking(move || {
                #[cfg(test)]
                let _membership = crate::test_support::join_env_scope(ticket);
                persistence::persist_table_string_key(
                    path.as_deref(),
                    "search",
                    "image_provider",
                    id,
                )
            })
            .await;
            match result {
                Ok(Ok(_)) => {
                    config
                        .search
                        .get_or_insert_with(Default::default)
                        .image_provider = Some(id.into());
                    app.show_command_result(
                        format!(
                            "{} · search.image_provider = {id}",
                            app.tr(MessageId::ConfigScopeSaved)
                        ),
                        StatusToastLevel::Success,
                    );
                }
                Ok(Err(error)) => {
                    app.show_command_result(error.to_string(), StatusToastLevel::Error)
                }
                Err(error) => app.show_command_result(error.to_string(), StatusToastLevel::Error),
            }
        }
        Action::Web(provider, session_only) => {
            if config.saved_search_provider_is_outranked() {
                app.show_command_result(
                    app.tr(MessageId::SearchProviderLocked).into_owned(),
                    StatusToastLevel::Warning,
                );
                return;
            }
            let Ok(permit) = engine.tx_op.clone().try_reserve_owned() else {
                app.show_command_result(
                    app.tr(MessageId::CloudBusy).into_owned(),
                    StatusToastLevel::Warning,
                );
                return;
            };
            if !session_only {
                let path = app.config_path.clone();
                #[cfg(test)]
                let ticket = crate::test_support::env_scope_ticket();
                let result = tokio::task::spawn_blocking(move || {
                    #[cfg(test)]
                    let _membership = crate::test_support::join_env_scope(ticket);
                    persistence::persist_search_selection(path.as_deref(), provider)
                })
                .await
                .map_err(anyhow::Error::from)
                .and_then(|value| value);
                if let Err(error) = result {
                    app.show_command_result(
                        app.tr(MessageId::SearchConsentPinFailed)
                            .replace("{error}", &error.to_string()),
                        StatusToastLevel::Error,
                    );
                    return;
                }
            }
            app.select_search_provider(config, provider, session_only);
            engine.send_reserved_op(
                permit,
                Op::SelectSearchProvider {
                    provider,
                    session_only,
                },
            );
            let scope = app.tr(if session_only {
                MessageId::ConfigScopeSession
            } else {
                MessageId::ConfigScopeSaved
            });
            let value = if let Some(provider) = provider {
                provider.display_name().to_owned()
            } else {
                let config = app.search_config(config);
                format!(
                    "{} → {}",
                    app.tr(MessageId::SearchProviderAuto),
                    route_name(
                        app.ui_locale,
                        &config,
                        model_search(app, &config),
                        config.search_third_party_resolution().value
                    )
                )
            };
            app.show_command_result(
                app.tr(MessageId::ConfigSearchUpdated)
                    .replace("{scope}", &scope)
                    .replace("{value}", &value),
                StatusToastLevel::Success,
            );
        }
        Action::Pick(_) => {}
    }
}

impl SearchPicker {
    pub(crate) fn new(
        config: &Config,
        locale: Locale,
        filter: &str,
        request: Option<&SearchConsentRequest>,
    ) -> Self {
        Self::for_route(
            config,
            locale,
            filter,
            request,
            None,
            config.search_third_party_resolution().value,
            false,
        )
    }

    fn for_route(
        config: &Config,
        locale: Locale,
        filter: &str,
        request: Option<&SearchConsentRequest>,
        native: Option<&str>,
        third_party: SearchThirdParty,
        session: bool,
    ) -> Self {
        let mut rows = config.search_setup_catalog();
        for row in &mut rows {
            row.capabilities.retain(|capability| capability != "image");
        }
        if request.is_none() {
            rows.extend(config.image_search_setup_catalog());
        }
        let resolved = config.search_provider_resolution();
        let source = match resolved.source {
            SearchProviderSource::Config => "[search] provider",
            SearchProviderSource::EnvOverride => "CODEWHALE_SEARCH_PROVIDER",
            _ => resolved.source.as_str(),
        };
        let scope = tr(locale, MessageId::ConfigScopeSession);
        let active_value = route_name(locale, config, native, third_party);
        let active = tr(locale, MessageId::ConfigCommandSource)
            .replace("{value}", &active_value)
            .replace("{source}", if session { &scope } else { source });
        let chosen = request
            .and_then(|r| r.providers.get(r.selected))
            .map_or_else(
                || {
                    if matches!(
                        resolved.source,
                        SearchProviderSource::Config | SearchProviderSource::EnvOverride
                    ) {
                        resolved.provider.as_str().to_owned()
                    } else {
                        SEARCH_PROVIDER_ANY.to_owned()
                    }
                },
                |option| option.id.clone(),
            );
        let pending = request.map(|r| r.providers.iter().map(|option| option.id.clone()).collect());
        let mut automatic = config.clone();
        let first = automatic.select_search_provider(None);
        let recipient = request
            .and_then(|request| {
                request
                    .providers
                    .iter()
                    .find(|p| p.id == SEARCH_PROVIDER_ANY)
            })
            .and_then(|any| {
                rows.iter()
                    .find(|row| row.label == any.label)
                    .map(|row| (row, any))
            });
        if let Some(mut row) = automatic
            .search_setup_catalog()
            .into_iter()
            .find(|row| row.id == first.as_str())
        {
            let automatic_label = tr(
                locale,
                if request.is_some() {
                    MessageId::SearchConsentProviderAny
                } else {
                    MessageId::SearchProviderAuto
                },
            );
            if let Some((target, option)) = recipient {
                row = target.clone();
                row.label = format!("{automatic_label} → {}", target.label);
                if row.access != "self-hosted" {
                    row.access = if option.keyless { "keyless" } else { "keyed" }.into();
                }
            } else if let Some(name) =
                native.filter(|_| automatic.search_native() != Some(false) && row.ready)
            {
                row.label = format!("{automatic_label} → {name}");
                row.access = "model".into();
                row.reason = if automatic.search_native() == Some(true) {
                    "search.native = true".to_owned()
                } else {
                    format!("search.native · {}", SearchProviderSource::Default.as_str())
                };
            } else {
                row.label = if third_party == SearchThirdParty::Off && row.access != "self-hosted" {
                    format!(
                        "{automatic_label} · {}",
                        tr(locale, MessageId::ConfigValueOff)
                    )
                } else {
                    format!("{automatic_label} → {}", first.display_name())
                };
                row.reason = format!(
                    "{} · {}",
                    automatic.search_provider_resolution().source.as_str(),
                    row.reason
                );
            }
            row.id = SEARCH_PROVIDER_ANY.into();
            row.aliases = vec!["auto".into()];
            row.setup_url = None;
            row.capabilities = vec!["web".into()];
            rows.insert(0, row);
        }
        let mut view = Self {
            locale,
            rows,
            chosen,
            active,
            pending,
            filter: String::new(),
            selected: 0,
            option: 0,
            step: Step::Browse,
            image: String::new(),
            hits: RefCell::default(),
            test_config: None,
            checking: None,
            result: None,
            native_first: config.search.as_ref().and_then(|s| s.native) == Some(true),
            automatic: first,
            third_party,
            restricted: config.network.is_some(),
            web_enabled: config.features().enabled(Feature::WebSearch),
        };
        view.filter_text(filter);
        view.selected = view
            .matches()
            .iter()
            .position(|row| row.id == view.chosen)
            .unwrap_or(0);
        view
    }

    pub(super) fn restart(&mut self, id: &str) {
        self.chosen = id.to_owned();
        self.filter.clear();
        self.selected = self
            .matches()
            .iter()
            .position(|row| row.id == id)
            .unwrap_or(0);
        self.step(Step::Browse);
    }

    fn text(&self, id: MessageId) -> String {
        tr(self.locale, id).into_owned()
    }

    fn matches(&self) -> Vec<&SearchSetupEntry> {
        let query = self.filter.trim().to_lowercase();
        self.rows
            .iter()
            .filter(|row| {
                std::iter::once(&row.id)
                    .chain([&row.label, &row.access])
                    .chain(&row.aliases)
                    .chain(&row.capabilities)
                    .any(|value| value.to_lowercase().contains(&query))
            })
            .collect()
    }

    fn row(&self) -> Option<&SearchSetupEntry> {
        self.matches().get(self.selected).copied()
    }

    fn filter_text(&mut self, value: &str) {
        self.filter.extend(
            value
                .chars()
                .filter(|ch| !ch.is_control())
                .take(96usize.saturating_sub(self.filter.chars().count())),
        );
        self.selected = 0;
        *self.hits.get_mut() = SetupHits::default();
    }

    fn image_id(&self) -> Option<&'static str> {
        match self.row()?.id.as_str() {
            "duckduckgo_images" => Some("duckduckgo_images"),
            "deepseek_search" => Some("deepseek_search"),
            _ => None,
        }
    }

    fn options(&self) -> Vec<(OptionKind, String)> {
        let Some(row) = self.row() else {
            return Vec::new();
        };
        let mut choices = Vec::new();
        if matches!(self.step, Step::Test | Step::Image) {
            choices.push((OptionKind::Cancel, self.text(MessageId::SetupActionCancel)));
            choices.push((
                OptionKind::Confirm,
                self.text(if self.step == Step::Test {
                    MessageId::CloudAllowOnce
                } else {
                    MessageId::SearchProviderSave
                }),
            ));
            return choices;
        }
        if let Some(allowed) = &self.pending {
            if allowed.contains(&row.id) && (row.editable || row.id == SEARCH_PROVIDER_ANY) {
                choices.push((
                    OptionKind::Choose,
                    self.text(MessageId::CtxInspActionSelect),
                ));
            }
        } else if self.image_id().is_some() {
            if row.ready && row.editable {
                choices.push((
                    OptionKind::Image,
                    self.text(MessageId::SearchProviderImages),
                ));
            }
        } else if row.editable {
            if row.ready || row.id == SEARCH_PROVIDER_ANY {
                choices.push((
                    OptionKind::Session,
                    self.text(MessageId::SearchProviderSession),
                ));
                choices.push((
                    OptionKind::Save,
                    self.text(if row.id == SEARCH_PROVIDER_ANY {
                        MessageId::SearchProviderReset
                    } else {
                        MessageId::SearchProviderSave
                    }),
                ));
            }
            if row.ready
                && self.test_config.is_some()
                && row.id != SEARCH_PROVIDER_ANY
                && self.checking.is_none()
            {
                choices.push((OptionKind::Test, self.text(MessageId::ProviderKeysTest)));
            }
        }
        if row.setup_url.is_some() {
            choices.push((OptionKind::Setup, self.text(MessageId::CtxMenuOpenLink)));
        }
        choices
    }

    fn move_by(&mut self, delta: isize) -> ViewAction {
        let count = if self.step == Step::Browse {
            self.matches().len()
        } else {
            self.options().len()
        };
        if count > 0 {
            let cursor = if self.step == Step::Browse {
                &mut self.selected
            } else {
                &mut self.option
            };
            *cursor = (*cursor as isize + delta).rem_euclid(count as isize) as usize;
        }
        ViewAction::Redraw
    }

    fn step(&mut self, step: Step) -> ViewAction {
        self.step = step;
        self.option = 0;
        *self.hits.get_mut() = SetupHits::default();
        self.result = None;
        ViewAction::Redraw
    }

    fn back(&mut self) -> ViewAction {
        match self.step {
            Step::Browse if self.filter.is_empty() => ViewAction::Close,
            Step::Browse => {
                self.filter.clear();
                self.filter_text("");
                ViewAction::Redraw
            }
            Step::Details => self.step(Step::Browse),
            _ => self.step(Step::Details),
        }
    }

    fn activate(&mut self) -> ViewAction {
        let Some(row) = self.row() else {
            return ViewAction::None;
        };
        if self.step == Step::Browse {
            return self.step(Step::Details);
        }
        let Some((option, _)) = self.options().get(self.option).cloned() else {
            return ViewAction::None;
        };
        let provider = SearchProvider::parse(&row.id);
        let selected = match option {
            OptionKind::Setup => {
                return ViewAction::Emit(ViewEvent::SearchProvider(Action::Setup(
                    row.setup_url.clone().unwrap_or_default(),
                )));
            }
            OptionKind::Session | OptionKind::Save => {
                Action::Web(provider, matches!(option, OptionKind::Session))
            }
            OptionKind::Choose => Action::Pick(row.id.clone()),
            OptionKind::Cancel => return self.back(),
            OptionKind::Test => return self.step(Step::Test),
            OptionKind::Image => return self.step(Step::Image),
            OptionKind::Confirm if self.step == Step::Image => {
                let Some(id) = self.image_id() else {
                    return ViewAction::None;
                };
                Action::Image(id)
            }
            OptionKind::Confirm => {
                let (Some(config), Some(provider)) = (self.test_config.clone(), provider) else {
                    return ViewAction::None;
                };
                let (send, receive) = oneshot::channel();
                self.checking = Some(receive);
                tokio::spawn(async move {
                    let result =
                        codewhale_engine::tools::web_search::test_provider(&config, provider).await;
                    let _ = send.send(result);
                });
                return self.step(Step::Details);
            }
        };
        ViewAction::EmitAndClose(ViewEvent::SearchProvider(selected))
    }

    fn fallback(&self, row: &SearchSetupEntry) -> Option<String> {
        if self.pending.is_some()
            || !self.web_enabled
            || !row.ready
            || self.third_party != SearchThirdParty::On
            || self.restricted
        {
            return None;
        }
        let provider = if row.id == SEARCH_PROVIDER_ANY {
            self.automatic
        } else {
            SearchProvider::parse(&row.id)?
        };
        let mut hops = Vec::new();
        if row.access == "model" {
            hops.push(provider.display_name());
        }
        match provider {
            SearchProvider::Exa
            | SearchProvider::ExaApi
            | SearchProvider::Bing
            | SearchProvider::BaiduHtml => {}
            SearchProvider::DuckDuckGo if row.access == "self-hosted" => {}
            SearchProvider::DuckDuckGo => hops.push("Bing"),
            _ => hops.extend(["DuckDuckGo", "Bing"]),
        }
        (!hops.is_empty()).then(|| format!("→ {}", hops.join(" → ")))
    }

    fn render_details(&self, window: &mut SetupWindow, row: &SearchSetupEntry) {
        let details = format!(
            "{} · {} · {}",
            row.label,
            label(self.locale, &row.access),
            row.capabilities.join(" / ")
        );
        window.text(SetupText::new(Tone::Accent, details));
        if self.step == Step::Test {
            window.text(
                SetupText::new(
                    Tone::Warning,
                    self.text(MessageId::SearchProviderSample)
                        .replace("{query}", "Codewhale documentation")
                        .replace("{provider}", &row.label),
                )
                .cut_last(),
            );
        } else if self.step == Step::Image {
            window.text(
                SetupText::new(
                    Tone::Warning,
                    if self.image_id() == Some("deepseek_search") {
                        self.text(MessageId::SearchProviderPaidImages)
                    } else {
                        "DuckDuckGo Images · duckduckgo.com".into()
                    },
                )
                .cut_last(),
            );
        } else {
            window.text(SetupText::new(
                if row.ready {
                    Tone::Normal
                } else {
                    Tone::Warning
                },
                &row.reason,
            ));
            if !row.editable {
                window.text(SetupText::new(
                    Tone::Warning,
                    self.text(MessageId::SearchProviderLocked),
                ));
            }
            if let Some(link) = &row.setup_url {
                window.text(SetupText::new(Tone::Muted, link).if_room());
            }
            if self.image_id().is_some() && row.ready && row.access == "keyed" {
                window.text(SetupText::new(
                    Tone::Muted,
                    self.text(MessageId::ConfigCommandSource)
                        .replace("{value}", &self.text(MessageId::SearchProviderKeyed))
                        .replace("{source}", &row.source),
                ));
            }
            if self.pending.is_none() && self.image_id().is_none() {
                if row.id != SEARCH_PROVIDER_ANY && !self.native_first {
                    window.text(
                        SetupText::new(Tone::Muted, self.text(MessageId::SearchProviderNative))
                            .if_room(),
                    );
                }
                if let Some(fallback) = self.fallback(row) {
                    window.text(SetupText::new(Tone::Muted, fallback).if_room());
                } else if self.third_party != SearchThirdParty::On && row.access != "self-hosted" {
                    window.text(
                        SetupText::new(
                            Tone::Muted,
                            format!("search.third_party = {}", self.third_party.as_str()),
                        )
                        .if_room(),
                    );
                }
            }
            if let Some((tone, ref result)) = self.result {
                window.text(SetupText::new(tone, result));
            }
            if self.checking.is_some() {
                window.text(SetupText::new(Tone::Muted, "…"));
            }
        }
        window.list(
            self.options()
                .into_iter()
                .enumerate()
                .map(|(i, (_, name))| SetupRow::choice(i, name, i == self.option))
                .collect(),
        );
    }
}

impl ModalView for SearchPicker {
    fn kind(&self) -> ModalKind {
        ModalKind::Config
    }
    fn set_locale(&mut self, locale: Locale) {
        self.locale = locale;
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn input_context_id(&self) -> usize {
        self.step as usize
    }
    fn handle_key(&mut self, key: KeyEvent) -> ViewAction {
        if key.kind != KeyEventKind::Press
            || !key.modifiers.difference(KeyModifiers::SHIFT).is_empty()
        {
            return ViewAction::None;
        }
        if self.checking.is_some() {
            return if key.code == KeyCode::Esc {
                ViewAction::Close
            } else {
                ViewAction::None
            };
        }
        match key.code {
            KeyCode::Up => self.move_by(-1),
            KeyCode::Down | KeyCode::Tab => self.move_by(1),
            KeyCode::Esc => self.back(),
            KeyCode::Enter => self.activate(),
            KeyCode::Backspace if self.step == Step::Browse => {
                self.filter.pop();
                self.filter_text("");
                ViewAction::Redraw
            }
            KeyCode::Char(ch) if self.step == Step::Browse => {
                self.filter_text(&ch.to_string());
                ViewAction::Redraw
            }
            _ => ViewAction::None,
        }
    }
    fn handle_paste(&mut self, text: &str) -> bool {
        if self.step == Step::Browse {
            self.filter_text(text);
        }
        true
    }
    fn handle_mouse(&mut self, mouse: MouseEvent) -> ViewAction {
        if self.checking.is_some() {
            return ViewAction::None;
        }
        match mouse.kind {
            MouseEventKind::ScrollUp => self.move_by(-1),
            MouseEventKind::ScrollDown => self.move_by(1),
            MouseEventKind::Down(MouseButton::Left) => {
                let pos = Position::new(mouse.column, mouse.row);
                let row = self
                    .hits
                    .borrow()
                    .rows
                    .iter()
                    .find_map(|(rect, id)| rect.contains(pos).then_some(*id));
                let action = self
                    .hits
                    .borrow()
                    .actions
                    .iter()
                    .find_map(|(rect, id)| rect.contains(pos).then_some(*id));
                if let Some(id) = row {
                    if self.step == Step::Browse {
                        self.selected = id;
                    } else {
                        self.option = id;
                    }
                    self.activate()
                } else {
                    match action {
                        Some(0) => self.move_by(1),
                        Some(1) => self.activate(),
                        Some(2) => self.back(),
                        _ => ViewAction::None,
                    }
                }
            }
            _ => ViewAction::None,
        }
    }
    fn tick(&mut self) -> ViewAction {
        let Some(rx) = self.checking.as_mut() else {
            return ViewAction::None;
        };
        let result = match rx.try_recv() {
            Err(oneshot::error::TryRecvError::Empty) => return ViewAction::None,
            Err(_) => (Tone::Error, self.text(MessageId::ConfigUnavailable)),
            Ok(Err(reason)) => (
                Tone::Error,
                codewhale_runtime::safe_label::safe_error_text(&reason),
            ),
            Ok(Ok(count)) => (
                Tone::Success,
                self.text(MessageId::SearchProviderSampleResult)
                    .replace("{count}", &count.to_string()),
            ),
        };
        self.result = Some(result);
        self.checking = None;
        ViewAction::Redraw
    }
    fn render(&self, area: Rect, buf: &mut Buffer) {
        let mut window = SetupWindow::browse(self.text(MessageId::CmdSearchProviderDescription));
        if self.step == Step::Browse {
            window.text(SetupText::new(Tone::Normal, &self.active));
            if !self.image.is_empty() {
                window.text(
                    SetupText::new(
                        Tone::Muted,
                        format!("search.image_provider = {}", self.image),
                    )
                    .if_room(),
                );
            }
            window.search(SetupSearch {
                typed: self.filter.clone(),
                resting: self.text(MessageId::HelpFilterPlaceholder),
                listening: true,
                ..Default::default()
            });
            let found = self.matches();
            if found.is_empty() {
                window.text(SetupText::new(
                    Tone::Muted,
                    self.text(MessageId::ProviderNoMatchesTitle),
                ));
            } else {
                window.list(
                    found
                        .into_iter()
                        .enumerate()
                        .map(|(i, row)| {
                            let ready = if row.ready {
                                label(self.locale, &row.access)
                            } else {
                                self.text(MessageId::SetupStatusNeedsAction)
                            };
                            let marker = if self.chosen == row.id || self.image == row.id {
                                codewhale_tui_kit::glyphs::CURRENT
                            } else {
                                codewhale_tui_kit::glyphs::AVAILABLE
                            };
                            SetupRow::choice(i, &row.label, i == self.selected)
                                .lead(marker)
                                .status(
                                    if row.ready {
                                        Tone::Muted
                                    } else {
                                        Tone::Warning
                                    },
                                    ready,
                                )
                        })
                        .collect(),
                );
            }
        } else if let Some(row) = self.row() {
            self.render_details(&mut window, row);
        }
        window.actions(vec![
            ActionHint::new("↑↓", self.text(MessageId::SearchConsentProviderHint)),
            ActionHint::new("Enter", self.text(MessageId::CtxInspActionSelect)),
            ActionHint::new("Esc", self.text(MessageId::SetupActionBack)),
        ]);
        *self.hits.borrow_mut() = window.render(area, buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enter(view: &mut SearchPicker) -> ViewAction {
        view.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
    }

    #[test]
    fn fallback_hints_respect_provider_and_search_consent() {
        let _guard = crate::test_support::lock_test_env();
        let _exa = crate::test_support::EnvVarGuard::set("EXA_API_KEY", "fixture");
        let mut view = SearchPicker::new(&Config::default(), Locale::En, "", None);
        assert_eq!(
            route_name(Locale::En, &Config::default(), None, SearchThirdParty::Off),
            tr(Locale::En, MessageId::ConfigValueOff)
        );
        view.third_party = SearchThirdParty::On;
        let hint = |view: &SearchPicker, id: &str| {
            let row = view.rows.iter().find(|row| row.id == id).unwrap();
            assert!(row.ready);
            view.fallback(row)
        };
        for id in ["exa", "exa-api", "bing", "baidu_html"] {
            assert_eq!(hint(&view, id), None);
        }
        assert_eq!(hint(&view, "duckduckgo").as_deref(), Some("→ Bing"));
        assert_eq!(
            hint(&view, "firecrawl").as_deref(),
            Some("→ DuckDuckGo → Bing")
        );
        for permission in [SearchThirdParty::Off, SearchThirdParty::Ask] {
            view.third_party = permission;
            assert_eq!(hint(&view, "firecrawl"), None);
        }
        let mut config = Config::default();
        let search = config.search.get_or_insert_with(Default::default);
        search.base_url = Some("https://search.example.org".into());
        search.third_party = Some(SearchThirdParty::On);
        let private = SearchPicker::new(&config, Locale::En, "", None);
        assert_eq!(hint(&private, "duckduckgo"), None);
    }

    #[tokio::test]
    async fn automatic_search_checks_the_active_endpoint_credentials_and_pins() {
        let home = crate::test_support::SealedHome::new();
        let _provider = crate::test_support::EnvVarGuard::remove("CODEWHALE_SEARCH_PROVIDER");
        let _legacy = crate::test_support::EnvVarGuard::remove("DEEPSEEK_SEARCH_PROVIDER");
        let _tavily = crate::test_support::EnvVarGuard::remove("TAVILY_API_KEY");
        let mut config = Config::default();
        let mut app = App::new(
            crate::tui::test_support::test_tui_options(home.codewhale_home()),
            &config,
        );
        app.ui_locale = Locale::En;
        app.api_provider = codewhale_config::ProviderKind::Deepseek;
        app.active_route_base_url = app.api_provider.provider().default_base_url().into();
        app.model = "deepseek-flash".into();
        app.auto_model = false;
        app.offline_mode = false;
        app.onboarding_needs_api_key = false;
        let path = home.codewhale_home().join("config.toml");
        app.config_path = Some(path.clone());
        std::fs::write(&path, "[search]\nthird_party = 'ask'\n").unwrap();
        open(&mut app, &config, "").await;
        let mut pending = app.view_stack.pop().unwrap();
        let asking = pending.as_any_mut().downcast_mut::<SearchPicker>().unwrap();
        assert_eq!(asking.third_party, SearchThirdParty::Ask);
        assert!(asking.fallback(asking.row().unwrap()).is_none());
        std::fs::write(&path, "[search]\nthird_party = 'on'\n").unwrap();
        open(&mut app, &config, "").await;
        let mut modal = app.view_stack.pop().unwrap();
        let view = modal.as_any_mut().downcast_mut::<SearchPicker>().unwrap();
        let row = view.row().unwrap();
        assert_eq!(row.id, SEARCH_PROVIDER_ANY);
        assert_eq!(row.access, "model");
        assert_eq!(view.third_party, SearchThirdParty::On);
        assert_eq!(
            row.label,
            format!("Automatic → {}", app.api_provider.provider().display_name())
        );
        assert!(view.active.contains("Model"));
        assert_eq!(
            view.fallback(row).as_deref(),
            Some("→ Firecrawl → DuckDuckGo → Bing")
        );
        config.select_search_provider(Some(SearchProvider::Bing));
        assert_eq!(
            route_name(
                Locale::En,
                &config,
                model_search(&app, &config),
                SearchThirdParty::On
            ),
            "Bing"
        );
        config.search.as_mut().unwrap().native = Some(true);
        assert!(
            route_name(
                Locale::En,
                &config,
                model_search(&app, &config),
                SearchThirdParty::On
            )
            .contains("Model")
        );
        app.offline_mode = true;
        assert_eq!(model_search(&app, &config), None);
        app.offline_mode = false;
        app.onboarding_needs_api_key = true;
        assert_eq!(model_search(&app, &config), None);
        app.onboarding_needs_api_key = false;
        app.active_route_base_url = "https://compatible.example/v1".into();
        assert_eq!(model_search(&app, &config), None);
    }

    #[tokio::test]
    async fn a_temporary_provider_survives_same_session_refresh_but_never_overwrites_the_saved_key()
    {
        let home = crate::test_support::SealedHome::new();
        let _provider = crate::test_support::EnvVarGuard::remove("CODEWHALE_SEARCH_PROVIDER");
        let _legacy = crate::test_support::EnvVarGuard::remove("DEEPSEEK_SEARCH_PROVIDER");
        let path = home.codewhale_home().join("config.toml");
        let body = "[search]\nprovider = 'tavily'\napi_key = 'tvly-fixture'\n";
        std::fs::write(&path, body).unwrap();
        let mut config = codewhale_runtime::config::parse_config_base(body).unwrap();
        config.loaded_config_path = Some(path.clone());
        let mut app = App::new(
            crate::tui::test_support::test_tui_options(home.codewhale_home()),
            &config,
        );
        app.config_path = Some(path.clone());
        app.ui_locale = Locale::En;
        app.set_current_session_id(Some("original".into()));
        app.select_search_provider(&mut config, Some(SearchProvider::Exa), true);
        app.set_current_session_id(Some("original".into()));
        let active = crate::tui::ui::build_engine_config(&app, &config);
        assert_eq!(active.search_provider, SearchProvider::Exa);
        assert!(active.search_api_key.is_none());
        assert!(!active.search_consent_implied);
        assert_eq!(config.active_search_key(), Some("tvly-fixture"));
        open(&mut app, &config, "").await;
        let mut modal = app.view_stack.pop().unwrap();
        let picker = modal.as_any_mut().downcast_mut::<SearchPicker>().unwrap();
        assert_eq!(picker.chosen, "exa");
        assert!(picker.active.contains("SESSION"));
        assert!(picker.active.contains("tavily"));
        config.search.as_mut().unwrap().image_provider = Some("deepseek_search".into());
        app.set_current_session_id(Some("new".into()));
        let active = crate::tui::ui::build_engine_config(&app, &config);
        assert_eq!(active.search_provider, SearchProvider::Tavily);
        assert_eq!(active.search_api_key.as_deref(), Some("tvly-fixture"));
        assert_eq!(
            config.search.as_ref().unwrap().image_provider.as_deref(),
            Some("deepseek_search")
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), body);
        app.select_search_provider(&mut config, None, true);
        assert_eq!(app.search_override(&config), Some(None));
        std::fs::write(&path, "[search]\nprovider = 'bing'\n").unwrap();
        app.set_current_session_id(Some("resumed".into()));
        open(&mut app, &config, "").await;
        let mut modal = app.view_stack.pop().unwrap();
        let picker = modal.as_any_mut().downcast_mut::<SearchPicker>().unwrap();
        assert_eq!(picker.chosen, "bing");
        assert!(!picker.active.contains("SESSION"));
    }

    #[test]
    fn alias_opens_details_before_a_session_switch() {
        let _guard = crate::test_support::lock_test_env();
        let _provider = crate::test_support::EnvVarGuard::remove("CODEWHALE_SEARCH_PROVIDER");
        let _legacy = crate::test_support::EnvVarGuard::remove("DEEPSEEK_SEARCH_PROVIDER");
        let mut view = SearchPicker::new(&Config::default(), Locale::En, "exa-mcp", None);
        assert_eq!(view.matches().len(), 1);
        assert!(matches!(enter(&mut view), ViewAction::Redraw));
        assert!(matches!(view.back(), ViewAction::Redraw));
        assert!(matches!(enter(&mut view), ViewAction::Redraw));
        assert!(matches!(
            enter(&mut view),
            ViewAction::EmitAndClose(ViewEvent::SearchProvider(Action::Web(
                Some(SearchProvider::Exa),
                true
            )))
        ));
    }

    #[test]
    fn image_selection_remains_available_with_an_overridden_private_text_endpoint() {
        let _guard = crate::test_support::lock_test_env();
        let _provider =
            crate::test_support::EnvVarGuard::set("CODEWHALE_SEARCH_PROVIDER", "duckduckgo");
        let _key = crate::test_support::EnvVarGuard::set("DEEPSEEK_API_KEY", "configured");
        let mut config = Config::default();
        config.search.get_or_insert_with(Default::default).base_url =
            Some("https://search.example.org".into());
        let mut view = SearchPicker::new(&config, Locale::En, "image", None);
        assert_eq!(view.matches().len(), 2);
        assert!(
            view.rows
                .iter()
                .any(|row| row.id == "duckduckgo" && !row.editable && row.access == "self-hosted")
        );
        let public = view.row().unwrap();
        assert_eq!(public.reason, "duckduckgo.com");
        assert_eq!(public.access, "keyless");
        assert!(
            view.options()
                .iter()
                .all(|(kind, _)| matches!(kind, OptionKind::Image))
        );
        view.selected = 1;
        assert_eq!(view.row().unwrap().source, "environment");
        assert!(matches!(enter(&mut view), ViewAction::Redraw));
        assert!(matches!(enter(&mut view), ViewAction::Redraw));
        assert!(view.step == Step::Image);
        view.move_by(1);
        assert!(matches!(
            enter(&mut view),
            ViewAction::EmitAndClose(ViewEvent::SearchProvider(Action::Image("deepseek_search")))
        ));
    }

    #[test]
    fn test_and_paid_images_default_to_cancel() {
        let _guard = crate::test_support::lock_test_env();
        let _provider = crate::test_support::EnvVarGuard::remove("CODEWHALE_SEARCH_PROVIDER");
        let _legacy = crate::test_support::EnvVarGuard::remove("DEEPSEEK_SEARCH_PROVIDER");
        let _key = crate::test_support::EnvVarGuard::set("DEEPSEEK_API_KEY", "configured");
        for image in [false, true] {
            let mut view = SearchPicker::new(&Config::default(), Locale::En, "deepseek", None);
            let id = if image { "deepseek_search" } else { "deepseek" };
            view.selected = view.matches().iter().position(|row| row.id == id).unwrap();
            view.test_config = Some(Box::default());
            assert!(matches!(enter(&mut view), ViewAction::Redraw));
            view.option = view
                .options()
                .iter()
                .position(|(kind, _)| {
                    matches!(
                        (kind, image),
                        (OptionKind::Test, false) | (OptionKind::Image, true)
                    )
                })
                .unwrap();
            assert!(matches!(enter(&mut view), ViewAction::Redraw));
            assert!(matches!(view.step, Step::Test | Step::Image));
            assert!(matches!(enter(&mut view), ViewAction::Redraw));
            assert!(view.step == Step::Details);
            assert!(view.checking.is_none());
        }
    }
}
