use std::collections::HashSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use sha2::{Digest, Sha256};
use tokio::sync::oneshot;

use crate::tui::app::App;
use crate::tui::footer_hints::TAB_ACCEPT;
use crate::tui::prompt_suggestion::{
    SuggestionLaunch, generate_suggestion, summarize_recent_messages,
};

const MIN_TYPED_CHARS: usize = 3;
const MAX_PROMPT_CHARS: usize = 240;
const MAX_KNOWN_KEYS: usize = 4_000;
const SUMMARY_MESSAGES: usize = 8;
const COMMAND_SIGILS: [char; 5] = ['/', '!', '#', '$', '@'];
#[derive(Debug, Clone, PartialEq, Eq)]
struct Origin {
    session: Option<String>,
    provider: Option<codewhale_runtime::config::ProviderIdentity>,
    model: String,
    workspace: PathBuf,
    messages: usize,
}

impl Origin {
    fn of(app: &App) -> Self {
        Self {
            session: app.current_session_id.clone(),
            provider: app.provider_identity.clone(),
            model: app.model.clone(),
            workspace: app.workspace.clone(),
            messages: app.api_messages.len(),
        }
    }

    fn still_holds(&self, app: &App) -> bool {
        app.can_offer_model_prediction()
            && (self.session.is_none() || self.session == app.current_session_id)
            && self.provider == app.provider_identity
            && self.model == app.model
            && self.workspace == app.workspace
            && self.messages <= app.api_messages.len()
    }
}

#[derive(Debug)]
struct Offer {
    text: String,
    origin: Option<Origin>,
}
#[derive(Debug)]
struct Request {
    origin: Origin,
    reply: oneshot::Receiver<String>,
    task: tokio::task::AbortHandle,
}

impl Drop for Request {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Debug, Default)]
struct WorkspacePrompts {
    workspace: Option<PathBuf>,
    saved: Option<oneshot::Receiver<HashSet<String>>>,
    known: HashSet<String>,
    prompts: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Prediction {
    offer: Option<Offer>,
    request: Option<Request>,
    history_enabled: bool,
    history: WorkspacePrompts,
    dismissed: bool,
}

impl Prediction {
    #[must_use]
    pub fn new(history_enabled: bool) -> Self {
        Self {
            history_enabled,
            ..Self::default()
        }
    }

    pub(crate) fn clear(&mut self) {
        self.offer = None;
        self.request = None;
    }

    pub(crate) fn withdraw_model_suggestion(&mut self) {
        self.request = None;
        self.offer = self.offer.take().filter(|offer| offer.origin.is_none());
    }

    pub(crate) fn offer(&mut self, text: impl Into<String>) {
        self.offer = Some(Offer {
            text: text.into(),
            origin: None,
        });
    }

    pub(crate) fn offered(&self) -> Option<&str> {
        self.offer.as_ref().map(|offer| offer.text.as_str())
    }

    pub(crate) fn history_enabled(&self) -> bool {
        self.history_enabled
    }

    pub(crate) fn set_history_enabled(&mut self, enabled: bool) {
        self.history_enabled = enabled;
        self.history = WorkspacePrompts::default();
    }

    pub(crate) fn forget_history(&mut self) {
        self.history.prompts.clear();
        self.history.saved = None;
    }

    pub(crate) fn remember(&mut self, workspace: &Path, prompt: &str) {
        let prompt = prompt.trim();
        if !self.history_enabled || !completable(prompt) {
            return;
        }
        let key = prompt_key(workspace, prompt);
        if self.history.workspace.as_deref() == Some(workspace) {
            self.history.prompts.retain(|known| known != prompt);
            self.history.prompts.push(prompt.to_string());
        }
        if self.history.known.insert(key.clone()) {
            append_key(key);
        }
    }

    fn complete(&self, draft: &str) -> Option<&str> {
        if !self.history_enabled || self.dismissed || draft.chars().count() < MIN_TYPED_CHARS {
            return None;
        }
        self.history
            .prompts
            .iter()
            .rev()
            .filter_map(|prompt| prompt.strip_prefix(draft))
            .find(|rest| !rest.trim().is_empty())
    }
}

fn completable(prompt: &str) -> bool {
    !prompt.starts_with(COMMAND_SIGILS)
        && !prompt.contains(char::is_control)
        && (MIN_TYPED_CHARS + 1..=MAX_PROMPT_CHARS).contains(&prompt.chars().count())
        && !codewhale_engine::session_peek::redact(prompt).1
}

fn prompt_key(workspace: &Path, prompt: &str) -> String {
    use std::fmt::Write as _;
    let mut hasher = Sha256::new();
    hasher.update(workspace.to_string_lossy().as_bytes());
    hasher.update([0]);
    hasher.update(prompt.as_bytes());
    hasher
        .finalize()
        .iter()
        .take(16)
        .fold(String::with_capacity(32), |mut key, byte| {
            let _ = write!(key, "{byte:02x}");
            key
        })
}

fn known_keys(path: &Path, text: &str) -> HashSet<String> {
    let mut keys: Vec<&str> = text.lines().filter(|line| line.len() == 32).collect();
    if keys.len() > MAX_KNOWN_KEYS {
        keys.drain(..keys.len() - MAX_KNOWN_KEYS / 2);
        let kept = keys.join("\n") + "\n";
        if let Err(error) = crate::composer_history::write_history_atomic(path, kept.as_bytes()) {
            tracing::debug!(%error, "workspace prompt index was not trimmed");
        }
    }
    keys.into_iter().map(str::to_string).collect()
}

fn read_keys_in_background() -> Option<oneshot::Receiver<HashSet<String>>> {
    let path = crate::composer_history::workspace_index_path()?;
    let (send, saved) = oneshot::channel();
    std::thread::spawn(move || {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let _ = send.send(known_keys(&path, &text));
    });
    Some(saved)
}

fn append_key(key: String) {
    let Some(path) = crate::composer_history::workspace_index_path() else {
        return;
    };
    std::thread::spawn(move || {
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| {
                let mut options = std::fs::OpenOptions::new();
                options.create(true).append(true);
                #[cfg(unix)]
                std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
                options
                    .open(&path)?
                    .write_all(format!("{key}\n").as_bytes())
            });
        if let Err(error) = written {
            tracing::debug!(%error, "workspace prompt index was not written");
        }
    });
}

impl App {
    fn can_offer_model_prediction(&self) -> bool {
        self.agent_focus.is_none()
            && self.queued_messages.is_empty()
            && self.queued_draft.is_none()
            && self.preparing_steers.is_empty()
            && self.pending_paste.is_none()
            && !self.paste_burst.is_buffering()
    }

    fn prediction_input_pending(&self) -> bool {
        !self.input.is_empty() || self.paste_burst.is_active()
    }

    pub(crate) fn request_prediction(&mut self, launch: SuggestionLaunch) {
        if self.prediction_input_pending() || !self.can_offer_model_prediction() {
            return;
        }
        let messages = self.api_messages.clone();
        let (send, reply) = oneshot::channel();
        let task = tokio::spawn(async move {
            let summary = summarize_recent_messages(&messages, SUMMARY_MESSAGES);
            if let Some(suggestion) = generate_suggestion(
                &launch.api_key,
                &launch.base_url,
                &launch.model,
                &summary,
                launch.openrouter_vendor.as_deref(),
            )
            .await
            {
                let _ = send.send(suggestion);
            }
        });
        self.prediction.request = Some(Request {
            origin: Origin::of(self),
            reply,
            task: task.abort_handle(),
        });
    }
    pub(crate) fn tick_prediction(&mut self) {
        self.retire_stale_draft_hints();
        if self.input.is_empty() {
            self.prediction.dismissed = false;
        }
        let stale_request = self
            .prediction
            .request
            .as_ref()
            .is_some_and(|request| !request.origin.still_holds(self));
        let stale_offer = self.prediction.offer.is_some() && self.current_offer().is_none();
        if stale_request || stale_offer {
            self.prediction.clear();
            self.needs_redraw = true;
        }
        if self.prediction_input_pending() {
            self.prediction.request = None;
            if self
                .prediction
                .offered()
                .is_some_and(|text| !text.starts_with(self.input.as_str()))
            {
                self.prediction.offer = None;
            }
        }
        if let Some(request) = self.prediction.request.as_mut() {
            match request.reply.try_recv() {
                Ok(text) => {
                    let origin = request.origin.clone();
                    self.prediction.offer = Some(Offer {
                        text,
                        origin: Some(origin),
                    });
                    self.prediction.request = None;
                    self.needs_redraw = true;
                }
                Err(oneshot::error::TryRecvError::Closed) => self.prediction.request = None,
                Err(oneshot::error::TryRecvError::Empty) => {}
            }
        }
        self.load_workspace_prompts();
    }

    fn load_workspace_prompts(&mut self) {
        if !self.prediction.history_enabled {
            return;
        }
        if self.prediction.history.workspace.as_deref() != Some(self.workspace.as_path()) {
            self.prediction.history = WorkspacePrompts {
                workspace: Some(self.workspace.clone()),
                saved: read_keys_in_background(),
                ..WorkspacePrompts::default()
            };
        }
        let Some(saved) = self.prediction.history.saved.as_mut() else {
            return;
        };
        let known = match saved.try_recv() {
            Ok(known) => known,
            Err(oneshot::error::TryRecvError::Empty) => return,
            Err(oneshot::error::TryRecvError::Closed) => HashSet::new(),
        };
        let sent_meanwhile = std::mem::take(&mut self.prediction.history.prompts);
        let mut prompts: Vec<String> = self
            .input_history
            .iter()
            .map(|prompt| prompt.trim())
            .filter(|prompt| {
                known.contains(&prompt_key(&self.workspace, prompt))
                    && completable(prompt)
                    && !sent_meanwhile.iter().any(|sent| sent == prompt)
            })
            .map(str::to_string)
            .collect();
        prompts.extend(sent_meanwhile);
        let history = &mut self.prediction.history;
        history.prompts = prompts;
        history.known.extend(known);
        history.saved = None;
    }

    fn current_offer(&self) -> Option<&str> {
        self.prediction
            .offer
            .as_ref()
            .filter(|offer| {
                offer
                    .origin
                    .as_ref()
                    .is_none_or(|origin| origin.still_holds(self))
            })
            .map(|offer| offer.text.as_str())
    }
    #[must_use]
    pub(crate) fn ghost(&self) -> Option<&str> {
        let draft = self.input.as_str();
        if self.agent_focus.is_some()
            || self.is_history_search_active()
            || self.history_index.is_some()
            || self.queued_draft.is_some()
            || self.selection_range().is_some()
            || self.selected_attachment_index.is_some()
            || self.oversized_paste_full_text.is_some()
        {
            return None;
        }
        if draft.is_empty() {
            return self.current_offer();
        }
        if self.vim_is_normal_mode()
            || draft.contains('\n')
            || draft.trim_start().starts_with(COMMAND_SIGILS)
            || self.cursor_position != draft.chars().count()
            || crate::tui::file_mention::partial_file_mention_at_cursor(draft, self.cursor_position)
                .is_some()
            || crate::tui::slash_menu::partial_inline_skill_mention_at_cursor(
                draft,
                self.cursor_position,
            )
            .is_some()
        {
            return None;
        }
        self.current_offer()
            .and_then(|text| text.strip_prefix(draft))
            .filter(|rest| !rest.is_empty())
            .or_else(|| self.prediction.complete(draft))
    }
    pub(crate) fn teaches_ghost(&self) -> bool {
        !crate::tui::footer_hints::retired(&self.footer_hint_uses, TAB_ACCEPT)
            && self
                .ghost()
                .is_some_and(|text| !text.starts_with("/fleet "))
    }

    pub(crate) fn accept_ghost(&mut self, now: Instant) -> bool {
        if self
            .paste_burst
            .newline_should_insert_instead_of_submit(now)
        {
            return false;
        }
        let Some(text) = self.ghost().map(str::to_string) else {
            return false;
        };
        self.insert_str(&text);
        self.prediction.offer = None;
        self.note_footer_hint_used(TAB_ACCEPT);
        true
    }

    pub(crate) fn dismiss_ghost(&mut self) {
        self.prediction.offer = None;
        self.prediction.dismissed = !self.input.is_empty();
        self.needs_redraw = true;
    }
}

#[cfg(test)]
mod tests;
