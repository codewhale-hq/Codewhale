use super::*;
use codewhale_runtime::config::SearchProvider;

pub enum SearchChange {
    Read,
    Select(Option<SearchProvider>),
    Reset(Option<SearchProvider>),
}

#[derive(Debug, thiserror::Error)]
pub enum SearchChangeError {
    #[error("Search provider is controlled by a higher priority configuration.")]
    Controlled,
    #[error("Thread does not support session search selection.")]
    Unsupported,
    #[error("Search provider is not ready.")]
    Unavailable,
    #[error("Thread cannot accept a search selection right now.")]
    Busy,
}

impl ActiveThreads {
    pub(super) fn restore_search_pin(&self, id: &str, engine: &EngineHandle) -> Result<()> {
        if let Some(&provider) = self.search_pins.get(id) {
            send_choice(engine, provider, true)?;
        }
        Ok(())
    }

    pub(super) fn refresh_search_options(&mut self, config: &Config) {
        for state in self.engines.values_mut() {
            state.search_config_stale = true;
        }
        if config.saved_search_provider_is_outranked() || config.runtime_chat_isolated {
            self.search_pins.clear();
        } else {
            let options = config.search_provider_options();
            let auto = config.clone().select_search_provider(None);
            self.search_pins.retain(|_, provider| {
                options
                    .iter()
                    .any(|option| option.id == provider.unwrap_or(auto).as_str())
            });
        }
    }
}

fn send_choice(
    engine: &EngineHandle,
    provider: Option<SearchProvider>,
    session_only: bool,
) -> Result<()> {
    engine
        .try_send(Op::SelectSearchProvider {
            provider,
            session_only,
        })
        .map_err(|_| SearchChangeError::Busy)?;
    Ok(())
}

impl RuntimeThreadManager {
    pub fn search_consent_allows_selection(&self, id: &str, selection: &str) -> bool {
        self.pending_approvals.lock().get(id).is_some_and(|entry| {
            entry
                .request
                .input
                .as_ref()
                .and_then(|value| value.pointer("/third_party_search/providers"))
                .and_then(Value::as_array)
                .is_some_and(|rows| rows.len() > 1 && rows.iter().any(|row| row["id"] == selection))
        })
    }

    pub fn bind_search_choice(
        &self,
        id: &str,
        choice: Option<codewhale_runtime::config::SearchProvider>,
    ) -> bool {
        let pending = self.pending_approvals.lock();
        pending.get(id).is_some_and(|entry| {
            entry.proposed.is_none()
                && entry.sender.is_some()
                && entry.request.approval_kind
                    == Some(codewhale_app_server_protocol::runtime::ApprovalKind::ThirdPartySearch)
                && entry
                    .publication
                    .as_ref()
                    .is_none_or(|source| source.bind_search_choice(choice))
        })
    }

    pub async fn thread_search_provider(
        &self,
        id: &str,
        change: SearchChange,
    ) -> Result<Option<&'static str>> {
        let _admission = self.config_admission.read().await;
        self.ensure_accepting_execution()?;
        let mut active = self.active.lock().await;
        let thread = self
            .store
            .load_thread(id)
            .with_context(|| format!("Thread not found: {id}"))?;
        let config = self.read_config();
        if thread.archived
            || thread.executor.is_some()
            || thread.environment.is_some()
            || config.runtime_chat_isolated
        {
            return Err(SearchChangeError::Unsupported.into());
        }
        if config.saved_search_provider_is_outranked() {
            if matches!(change, SearchChange::Read) {
                return Ok(None);
            }
            return Err(SearchChangeError::Controlled.into());
        }
        let selected = active.search_pins.get(id).copied();
        let (provider, session_only) = match change {
            SearchChange::Read => return Ok(selected.map(search_id)),
            SearchChange::Select(provider) => {
                let selected = provider
                    .unwrap_or_else(|| config.clone().select_search_provider(None))
                    .as_str();
                if !config
                    .search_provider_options()
                    .iter()
                    .any(|option| option.id == selected)
                {
                    return Err(SearchChangeError::Unavailable.into());
                }
                (provider, true)
            }
            SearchChange::Reset(_) if selected.is_none() => return Ok(None),
            SearchChange::Reset(provider) => (provider, false),
        };
        if let Some(state) = active.engines.get(id) {
            if state.active_turn.is_some() {
                return Err(SearchChangeError::Busy.into());
            }
            if !state.search_config_stale {
                send_choice(&state.engine, provider, session_only)?;
            }
        }
        if session_only {
            active.search_pins.insert(id.to_owned(), provider);
            Ok(Some(search_id(provider)))
        } else {
            active.search_pins.remove(id);
            Ok(None)
        }
    }
}

fn search_id(provider: Option<SearchProvider>) -> &'static str {
    provider.map_or(codewhale_runtime::config::SEARCH_PROVIDER_ANY, |choice| {
        choice.as_str()
    })
}
