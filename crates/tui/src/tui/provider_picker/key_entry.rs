use super::*;
use crate::tui::views::setup_window::{SetupField, SetupRow, SetupText, SetupWindow, Tone};
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::task::AbortHandle;

static NEXT_KEY_CHECK: AtomicU64 = AtomicU64::new(1);

pub(super) struct RunningKeyCheck {
    pub(super) id: u64,
    pub(super) task: Option<AbortHandle>,
    pub(super) proves_key: bool,
}

impl RunningKeyCheck {
    pub(super) fn begin() -> Self {
        Self {
            id: NEXT_KEY_CHECK.fetch_add(1, Ordering::Relaxed),
            task: None,
            proves_key: true,
        }
    }
}

impl Drop for RunningKeyCheck {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

impl ProviderPickerView {
    /// Open the picker already focused on `target` in its key-entry stage
    /// with a validation error message - the verify-then-persist handoff
    /// (#3875): when a submitted key fails live validation, drop the user
    /// back on that provider's key prompt with the provider's actual error
    /// instead of dead-ending with a status toast.
    #[must_use]
    pub fn new_for_key_entry_with_error(
        active: impl Into<ActiveProvider>,
        target: &codewhale_runtime::config::ProviderIdentity,
        config: &Config,
        runtime_status: Option<ProviderRuntimeStatus>,
        error: String,
    ) -> Option<Self> {
        config.verify_provider_identity(target).ok()?;
        let mut picker = Self::new_with_runtime_status(active, config, runtime_status);
        let idx = picker
            .rows
            .iter()
            .position(|row| row.identity.as_ref() == Some(target))?;
        picker.selected_idx = idx;
        picker.view = ProviderListView::Catalog;
        picker.stage = Stage::KeyEntry;
        picker.setup_screen.note_shown(&error);
        picker.key_entry_error = Some(error);
        Some(picker)
    }

    #[must_use]
    pub(crate) fn with_key_to_retry(
        mut self,
        api_key: Option<String>,
        base_url: Option<String>,
    ) -> Self {
        self.api_key_input = api_key.unwrap_or_default();
        if let Some(base_url) = base_url {
            self.rows[self.selected_idx].base_url.clone_from(&base_url);
            self.pending_base_url = Some(base_url);
        }
        self
    }

    pub(crate) fn key_check_id(&self) -> Option<u64> {
        self.key_check.as_ref().map(|check| check.id)
    }

    pub(crate) fn watch_key_check(&mut self, task: AbortHandle, proves_key: bool) {
        match self.key_check.as_mut() {
            Some(check) => {
                check.task = Some(task);
                check.proves_key = proves_key;
            }
            None => task.abort(),
        }
    }

    pub(crate) fn fail_key_check(&mut self, reason: String, keep_key: bool) {
        self.key_check = None;
        self.setup_screen.note_shown(&reason);
        self.key_entry_error = Some(reason);
        if !keep_key {
            self.forget_key_draft();
        }
    }

    pub(crate) fn with_saved_credentials(
        mut self,
        active: impl Into<ActiveProvider>,
        saved: &Config,
        runtime_status: Option<ProviderRuntimeStatus>,
    ) -> Self {
        let mut rows = Self::new_with_runtime_status(active, saved, runtime_status).rows;
        let Some(identity) = self.rows[self.selected_idx].identity.clone() else {
            return self;
        };
        let Some(idx) = rows
            .iter()
            .position(|row| row.identity.as_ref() == Some(&identity))
        else {
            return self;
        };
        let checked = self.rows.swap_remove(self.selected_idx);
        let row = &mut rows[idx];
        row.base_url = checked.base_url;
        row.catalog_status = checked.catalog_status;
        row.supported_protocols = checked.supported_protocols;
        row.available_model_count = checked.available_model_count;
        row.default_route = checked.default_route;
        row.reasoning = checked.reasoning;
        row.capabilities = checked.capabilities;
        row.model_origin = checked.model_origin;
        row.billing_presentation = checked.billing_presentation;
        self.rows = rows;
        self.selected_idx = idx;
        self
    }

    pub(crate) fn continue_from(&mut self, previous: &Self) {
        self.setup_mode = previous.setup_mode;
        self.onboarding_mode = previous.onboarding_mode;
        self.show_all_providers = previous.show_all_providers;
        self.key_env_var.clone_from(&previous.key_env_var);
        self.key_from_browser = previous.key_from_browser;
        self.key_has_narrower_scope = previous.key_has_narrower_scope;
    }

    pub(super) fn forget_key_draft(&mut self) {
        self.api_key_input.clear();
        self.key_from_browser = false;
        self.key_has_narrower_scope = false;
    }

    fn drop_browser_key(&mut self) {
        if self.key_from_browser {
            self.api_key_input.clear();
        }
    }

    fn note_key_edited(&mut self) {
        self.key_entry_error = None;
        self.key_from_browser = false;
        self.key_has_narrower_scope = false;
    }

    pub(super) fn add_to_key_draft(&mut self, text: &str) {
        self.drop_browser_key();
        self.api_key_input.push_str(text);
        self.note_key_edited();
    }

    pub(super) fn check_typed_key(&mut self) -> ViewAction {
        let api_key = self.api_key_input.trim().to_string();
        let Some(identity) = self.selected_identity() else {
            return ViewAction::None;
        };
        self.key_entry_error = None;
        self.key_check = Some(RunningKeyCheck::begin());
        ViewAction::Emit(ViewEvent::ProviderPickerApiKeySubmitted {
            identity,
            api_key,
            base_url: self.pending_base_url.clone(),
        })
    }

    pub(crate) fn note_key_page(&mut self, opened: bool) {
        self.key_page_opened = Some(opened);
    }

    pub(super) fn has_saved_credential(&self) -> bool {
        self.selected_provider() != ProviderKind::OpenaiCodex
            && self
                .rows
                .get(self.selected_idx)
                .is_some_and(|row| row.has_key)
    }

    fn key_help(&self) -> (Option<String>, Option<String>, String) {
        let row = &self.rows[self.selected_idx];
        let base_url = self.pending_base_url.as_deref().unwrap_or(&row.base_url);
        if row.provider == ProviderKind::Custom
            && let Some(descriptor) = provider_descriptor(&row.provider_id).filter(|descriptor| {
                descriptor.base_url.trim_end_matches('/') == base_url.trim_end_matches('/')
            })
        {
            return (
                descriptor.credential_url,
                descriptor.docs_url,
                descriptor.guidance.unwrap_or_default(),
            );
        }
        let help = codewhale_config::provider::credential_help_for_route(row.provider, base_url);
        (
            help.credential_url.map(str::to_string),
            help.docs_url.map(str::to_string),
            help.guidance.to_string(),
        )
    }

    fn request_key_page(&self) -> ViewAction {
        if self.key_check.is_some() || self.key_entry_is_oauth_locked() {
            return ViewAction::None;
        }
        match self.key_help().0 {
            Some(url) => ViewAction::Emit(ViewEvent::ProviderPickerKeyPageRequested { url }),
            None => ViewAction::None,
        }
    }

    pub(super) fn click_key_page(&self, mouse: MouseEvent) -> ViewAction {
        let hit = self
            .key_page_hitbox
            .borrow()
            .is_some_and(|rect| rect.contains((mouse.column, mouse.row).into()));
        if hit {
            self.request_key_page()
        } else {
            ViewAction::None
        }
    }

    pub(super) fn handle_key_entry_key(&mut self, key: KeyEvent) -> ViewAction {
        if self.key_check.is_some() {
            if key.code == KeyCode::Esc {
                self.key_check = None;
            }
            return ViewAction::None;
        }
        match key.code {
            KeyCode::Esc => {
                if self.browser_sign_in_spec().is_some() {
                    self.back_to_key_source_choice();
                    return ViewAction::None;
                }
                // Back to the route choice when one was made, so Esc undoes
                // one wizard step instead of discarding the whole flow.
                self.stage = if matches!(
                    self.selected_provider(),
                    ProviderKind::Xai | ProviderKind::Mistral
                ) {
                    Stage::SubscriptionAuthChoice
                } else if self.selected_provider() == ProviderKind::OpenaiCodex {
                    Stage::ChatgptAuthChoice
                } else if self.pending_base_url.is_some() {
                    Stage::StepfunBillingRoute
                } else {
                    Stage::List
                };
                self.forget_key_draft();
                self.key_page_opened = None;
                self.key_entry_error = None;
                self.pending_api_key = None;
                self.model_options.clear();
                self.model_selected_idx = 0;
                self.selected_model = None;
                ViewAction::None
            }
            KeyCode::Backspace => {
                if !self.key_entry_is_oauth_locked() {
                    self.drop_browser_key();
                    self.api_key_input.pop();
                    self.note_key_edited();
                }
                ViewAction::None
            }
            KeyCode::Char('h') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if !self.key_entry_is_oauth_locked() {
                    self.drop_browser_key();
                    self.api_key_input.pop();
                    self.note_key_edited();
                }
                ViewAction::None
            }
            KeyCode::Char('g') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.request_key_page()
            }
            KeyCode::F(1) if self.offers_more_help() => {
                self.setup_screen.more_help = !self.setup_screen.more_help;
                ViewAction::None
            }
            KeyCode::Enter => {
                if let Some(provider) = self.selected_plugin_provider() {
                    return ViewAction::EmitAndClose(
                        ViewEvent::ProviderPickerPluginOAuthRequested { provider },
                    );
                }
                if self.selected_provider() == ProviderKind::OpenaiCodex {
                    return ViewAction::EmitAndClose(
                        ViewEvent::ProviderPickerChatgptOAuthRequested,
                    );
                }
                if self.api_key_input.trim().is_empty() {
                    return if self.has_saved_credential() {
                        ViewAction::None
                    } else {
                        self.request_key_page()
                    };
                }
                self.check_typed_key()
            }
            KeyCode::Char(c)
                if !key.modifiers.intersects(
                    KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER,
                ) =>
            {
                if self.key_entry_is_oauth_locked() {
                    return ViewAction::None;
                }
                // Reject ASCII whitespace so a stray space/tab doesn't slip
                // into a credential; bracketed paste happens via the input
                // path that already trims on submit.
                if !c.is_whitespace() {
                    self.drop_browser_key();
                    self.api_key_input.push(c);
                    self.note_key_edited();
                }
                ViewAction::None
            }
            _ => ViewAction::None,
        }
    }

    fn env_var_for_selected_row(&self) -> String {
        let row = &self.rows[self.selected_idx];
        if row.provider == ProviderKind::Custom {
            return row
                .messages
                .iter()
                .find_map(|message| {
                    message
                        .strip_prefix("missing ")
                        .and_then(|rest| rest.split_once(" for custom provider"))
                        .map(|(env_name, _)| env_name.to_string())
                })
                .unwrap_or_else(|| format!("[providers.{}] api_key", row.provider_id));
        }
        Self::env_var_for(row.provider)
    }

    pub(super) fn key_step(&self, step: u8) -> String {
        self.tr(MessageId::KeyEntryStep)
            .replace("{step}", &step.to_string())
    }

    pub(super) fn for_provider(&self, id: MessageId) -> String {
        self.tr(id)
            .replace("{provider}", &self.rows[self.selected_idx].display_name)
    }

    fn key_entry_actions(&self, has_page: bool) -> Vec<ActionHint> {
        let back = || ActionHint::new("Esc", self.tr(MessageId::SetupActionBack));
        if self.key_check.is_some() {
            return vec![ActionHint::new(
                "Esc",
                self.tr(MessageId::SetupActionCancel),
            )];
        }
        let open_page = self.for_provider(MessageId::KeyEntryOpenPageAction);
        let mut actions = Vec::with_capacity(3);
        if !self.api_key_input.trim().is_empty() {
            actions.push(ActionHint::new(
                "Enter",
                self.tr(MessageId::SetupActionContinue),
            ));
            actions.push(back());
        } else if self.has_saved_credential() {
            actions.push(ActionHint::new(
                "Esc",
                self.tr(MessageId::KeyEntryKeepAction),
            ));
            if has_page {
                actions.push(ActionHint::new("Ctrl+G", open_page));
            }
        } else {
            if has_page {
                actions.push(ActionHint::new("Enter", open_page));
            }
            actions.push(back());
        }
        if self.offers_more_help() && !self.setup_screen.more_help {
            actions.insert(
                actions.len() - 1,
                ActionHint::new("F1", self.tr(MessageId::KeyEntryMoreHelp)),
            );
        }
        actions
    }

    fn unexpected_key_prefix(&self) -> Option<&'static str> {
        let prefix = self.browser_sign_in_spec()?.key_prefix?;
        let typed = self.api_key_input.trim();
        (!self.key_from_browser
            && !typed.is_empty()
            && !typed.starts_with(prefix)
            && !prefix.starts_with(typed))
        .then_some(prefix)
    }

    fn page_text(&self, id: MessageId, url: &str) -> SetupText {
        let words = self.for_provider(id);
        let (before, after) = words.split_once("{url}").unwrap_or((words.as_str(), ""));
        SetupText::new(Tone::Normal, before)
            .then(Tone::Accent, url)
            .then(Tone::Normal, after)
            .link()
    }

    fn environment_key_help(&self) -> Option<String> {
        let vars = self.env_var_for_selected_row();
        (!self.has_saved_credential() && !vars.is_empty() && !vars.starts_with('[')).then(|| {
            self.tr(MessageId::KeyEntryEnvHint)
                .replace("{vars}", &vars)
                .replace("{command}", "/connect")
        })
    }

    pub(crate) fn offers_more_help(&self) -> bool {
        self.stage == Stage::KeyEntry
            && self.key_check.is_none()
            && self.selected_plugin_provider().is_none()
            && self.selected_provider() != ProviderKind::OpenaiCodex
            && (self.environment_key_help().is_some() || self.key_help().1.is_some())
    }

    fn sign_in_only_window(&self, title: String) -> SetupWindow {
        let mut window = SetupWindow::new(title).aside("OAuth");
        window.notice(self.problem_notice());
        window
    }

    fn chatgpt_sign_in_window(&self) -> SetupWindow {
        let mut window =
            self.sign_in_only_window(self.rows[self.selected_idx].display_name.clone());
        if let Some(error) = &self.key_entry_error {
            window.text(SetupText::problem(error.as_str()));
        }
        window.text(SetupText::new(
            Tone::Normal,
            self.tr(MessageId::ChatgptAuthChoiceIntro),
        ));
        window.gap();
        window.list(vec![SetupRow::choice(
            0,
            self.tr(MessageId::ChatgptAuthChoicePkceOption),
            true,
        )]);
        window.actions(vec![
            ActionHint::new("Enter", self.tr(MessageId::SetupActionContinue)),
            ActionHint::new("Esc", self.tr(MessageId::SetupActionBack)),
        ]);
        window
    }

    fn key_field(&self) -> SetupField {
        let typed = if self.key_from_browser {
            "*".repeat(self.api_key_input.trim().chars().count())
        } else {
            mask_key(&self.api_key_input)
        };
        let (resting, resting_tone) = if self.has_saved_credential() {
            (MessageId::KeyEntryAlreadySet, Tone::Normal)
        } else {
            (MessageId::KeyEntryPlaceholder, Tone::Muted)
        };
        SetupField {
            mark: String::new(),
            typed,
            resting: self.tr(resting).into_owned(),
            resting_tone,
            aside: String::new(),
            refused: self.key_entry_error.is_some(),
        }
    }

    pub(super) fn key_entry_window(&self) -> SetupWindow {
        if let Some(provider) = self.selected_plugin_provider() {
            let mut window = self.sign_in_only_window(provider);
            window.text(SetupText::new(
                Tone::Normal,
                self.tr(MessageId::PluginOAuthBrowser),
            ));
            return window;
        }
        if self.selected_provider() == ProviderKind::OpenaiCodex {
            return self.chatgpt_sign_in_window();
        }
        let row = &self.rows[self.selected_idx];
        let typed = !self.api_key_input.trim().is_empty();
        let saved = self.has_saved_credential();
        let first_look = !typed && !saved;
        let (page, docs, guidance) = self.key_help();
        let normal = |words: String| SetupText::new(Tone::Normal, words);
        let muted = |words: String| SetupText::new(Tone::Muted, words);

        let mut window =
            SetupWindow::new(self.for_provider(MessageId::KeyEntryTitle)).aside(self.key_step(1));
        if self.key_entry_error.is_none() {
            window.notice(self.problem_notice());
        }
        window.field(self.key_field());
        if let Some(error) = &self.key_entry_error {
            window.text(SetupText::problem(error.as_str()));
        }
        if let Some(check) = &self.key_check {
            window.text(self.busy_text(self.for_provider(if check.proves_key {
                MessageId::KeyEntryChecking
            } else {
                MessageId::KeyEntryContacting
            })));
        }
        if self.own_address_blocks_browser_sign_in() {
            window.text(normal(
                self.for_provider(MessageId::BrowserSignInOwnAddress),
            ));
        }
        if let Some(prefix) = self.unexpected_key_prefix() {
            window.text(normal(
                self.for_provider(MessageId::KeyEntryPrefixHint)
                    .replace("{prefix}", prefix),
            ));
        }
        if first_look && self.key_entry_error.is_none() && self.key_page_opened.is_none() {
            window.text(normal(self.for_provider(MessageId::KeyEntryWhatIsAKey)));
        }
        if saved && !typed {
            window.text(normal(self.tr(MessageId::KeyEntryReplaceHint).into_owned()));
        }
        window.gap();
        if let Some(url) = page {
            let id = match self.key_page_opened {
                Some(false) if !typed => MessageId::KeyEntryPageNotOpened,
                Some(true) if !typed => {
                    window.text(normal(self.for_provider(MessageId::KeyEntryPageOpened)));
                    MessageId::KeyEntryPage
                }
                _ if first_look => MessageId::KeyEntryOpenPage,
                _ => MessageId::KeyEntryPage,
            };
            window.text(self.page_text(id, &url));
        } else if !guidance.is_empty() {
            window.text(normal(guidance));
        }
        if row.provider == ProviderKind::Moonshot
            && codewhale_runtime::config::moonshot_base_url_is_exact_kimi_code(&row.base_url)
        {
            window.text(muted(self.tr(MessageId::KimiCodePlanApiKeyHint).replace(
                "{console}",
                codewhale_config::descriptors::defaults::KIMI_CODE_MEMBERSHIP_PLAN_CONSOLE_URL,
            )));
            window.text(muted(self.tr(MessageId::KimiCodePlanRouteHint).replace(
                "{route}",
                "api.kimi.com/coding/v1 | api.kimi.ai/coding/v1",
            )));
            window.text(muted(
                self.tr(MessageId::KimiCodePlanNoImportHint).into_owned(),
            ));
        }
        if !saved || typed {
            window.text(muted(self.tr(MessageId::KeyEntryWillStore).into_owned()));
        }
        if self.setup_screen.more_help && self.offers_more_help() {
            window.gap();
            if let Some(words) = self.environment_key_help() {
                window.text(normal(words));
            }
            if let Some(url) = docs {
                let words = self.tr(MessageId::KeyEntryDocs);
                let (before, after) = words.split_once("{url}").unwrap_or((&*words, ""));
                window.text(
                    SetupText::new(Tone::Normal, before)
                        .then(Tone::Accent, url)
                        .then(Tone::Normal, after),
                );
            }
        }
        window.actions(self.key_entry_actions(self.key_help().0.is_some()));
        window
    }
}

fn mask_key(input: &str) -> String {
    let trimmed = input.trim();
    let len = trimmed.chars().count();
    if len == 0 {
        return String::new();
    }
    if len <= 4 {
        return "*".repeat(len);
    }
    let visible: String = trimmed
        .chars()
        .rev()
        .take(4)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    format!("{}{}", "*".repeat(len - 4), visible)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{EnvVarGuard, lock_test_env};

    fn press(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn open_page_key() -> KeyEvent {
        KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL)
    }

    fn screen(picker: &ProviderPickerView, width: u16, height: u16) -> String {
        let area = Rect::new(0, 0, width, height);
        let mut buf = Buffer::empty(area);
        picker.render(area, &mut buf);
        (0..height)
            .map(|y| (0..width).map(|x| buf[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
            .replace('│', " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn key_screen(config: &Config, provider: ProviderKind) -> ProviderPickerView {
        let mut picker = ProviderPickerView::new_for_missing_auth(
            ProviderKind::Deepseek,
            &config.test_identity_for_kind(provider),
            config,
            None,
        )
        .expect("the provider has a row");
        picker.enter_key_entry();
        picker
    }

    fn openrouter_with_key(key: &str) -> Config {
        let mut config = Config::default();
        config.providers = Some(codewhale_runtime::config::ProvidersConfig {
            openrouter: codewhale_runtime::config::ProviderConfig {
                api_key: Some(key.to_string()),
                ..Default::default()
            },
            ..Default::default()
        });
        config
    }

    fn requested_page(action: ViewAction) -> Option<String> {
        match action {
            ViewAction::Emit(ViewEvent::ProviderPickerKeyPageRequested { url }) => Some(url),
            _ => None,
        }
    }

    #[test]
    fn a_first_look_explains_the_key_and_where_it_goes() {
        let _env = lock_test_env();
        let _key = EnvVarGuard::remove("OPENROUTER_API_KEY");
        let picker = key_screen(&Config::default(), ProviderKind::Openrouter);
        for (width, height) in [(80, 24), (120, 32)] {
            let text = screen(&picker, width, height);
            for words in [
                "API key",
                "Step 1 of 2",
                "Paste your key here",
                "An API key is like a password",
                "https://openrouter.ai/settings/keys",
                "Your key will be stored on this computer.",
                "F1 more help",
            ] {
                assert!(text.contains(words), "{width}x{height} {words}:\n{text}");
            }
            for words in [
                "secret store",
                "metadata",
                "encrypted",
                "keychain",
                "OPENROUTER_API_KEY",
            ] {
                assert!(!text.contains(words), "{width}x{height} {words}:\n{text}");
            }
        }
    }

    #[test]
    fn f1_shows_more_help_in_the_same_window_and_typing_still_goes_to_the_key() {
        let _env = lock_test_env();
        let _key = EnvVarGuard::remove("OPENROUTER_API_KEY");
        let mut picker = key_screen(&Config::default(), ProviderKind::Openrouter);
        assert!(picker.offers_more_help());
        picker.handle_key(press(KeyCode::F(1)));
        for (width, height) in [(120, 32), (80, 24), (60, 20)] {
            let text = screen(&picker, width, height);
            for words in [
                "Set OPENROUTER_API_KEY and open /connect again.",
                "Docs: https://",
                "https://openrouter.ai/settings/keys",
                "Paste your key here",
                "Esc back",
            ] {
                assert!(text.contains(words), "{width}x{height} {words}: {text}");
            }
            assert!(!text.contains("more help"), "{text}");
        }
        picker.handle_key(press(KeyCode::Char('a')));
        assert!(picker.handle_paste("bc"));
        assert_eq!(picker.api_key_input, "abc");
        assert!(screen(&picker, 80, 24).contains("OPENROUTER_API_KEY"));
        picker.handle_key(press(KeyCode::F(1)));
        assert_eq!(picker.api_key_input, "abc");
        let text = screen(&picker, 80, 24);
        assert!(!text.contains("OPENROUTER_API_KEY"), "{text}");
        assert!(text.contains("F1 more help"), "{text}");
    }

    #[test]
    fn a_refused_key_shows_its_reason_and_an_error_line_until_it_is_edited() {
        let _env = lock_test_env();
        let _ascii = EnvVarGuard::remove("CODEWHALE_ASCII_SAFE");
        let _key = EnvVarGuard::remove("OPENROUTER_API_KEY");
        let mut picker = key_screen(&Config::default(), ProviderKind::Openrouter);
        let line_colour = |picker: &ProviderPickerView| {
            let area = Rect::new(0, 0, 100, 30);
            let mut buf = Buffer::empty(area);
            picker.render(area, &mut buf);
            area.positions()
                .find(|position| buf[*position].symbol() == "▔")
                .map(|position| buf[position].fg)
                .expect("a line under the field")
        };
        let calm = line_colour(&picker);
        picker.fail_key_check("OpenRouter did not accept this key.".to_string(), false);
        assert_ne!(line_colour(&picker), calm);
        assert!(screen(&picker, 80, 24).contains("OpenRouter did not accept this key."));
        picker.handle_key(press(KeyCode::Char('x')));
        assert_eq!(line_colour(&picker), calm);
        assert!(!screen(&picker, 80, 24).contains("did not accept"));
    }

    #[test]
    fn enter_without_a_key_opens_the_page_only_when_a_key_is_missing() {
        let _env = lock_test_env();
        let _key = EnvVarGuard::remove("OPENROUTER_API_KEY");
        let mut fresh = key_screen(&Config::default(), ProviderKind::Openrouter);
        let page = Some("https://openrouter.ai/settings/keys".to_string());
        assert_eq!(
            requested_page(fresh.handle_key(press(KeyCode::Enter))),
            page
        );
        assert_eq!(fresh.stage, Stage::KeyEntry);

        let mut saved = key_screen(
            &openrouter_with_key("saved-fixture"),
            ProviderKind::Openrouter,
        );
        assert!(matches!(
            saved.handle_key(press(KeyCode::Enter)),
            ViewAction::None
        ));
        assert_eq!(requested_page(saved.handle_key(open_page_key())), page);
        assert!(!screen(&saved, 80, 24).contains("saved-fixture"));
    }

    #[test]
    fn a_click_on_the_page_line_opens_the_same_page() {
        let _env = lock_test_env();
        let _key = EnvVarGuard::remove("OPENROUTER_API_KEY");
        let mut picker = key_screen(&Config::default(), ProviderKind::Openrouter);
        screen(&picker, 80, 24);
        let hit = picker.key_page_hitbox.borrow().expect("a page line");
        let click = |row| MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: hit.x,
            row,
            modifiers: KeyModifiers::NONE,
        };
        assert!(requested_page(picker.handle_mouse(click(hit.y))).is_some());
        assert!(requested_page(picker.handle_mouse(click(hit.y - 1))).is_none());
    }

    #[test]
    fn a_provider_without_a_page_offers_none() {
        let _env = lock_test_env();
        let mut config = Config::default();
        config.provider = Some("my_thing".to_string());
        config.providers = Some(codewhale_runtime::config::ProvidersConfig {
            custom: std::collections::HashMap::from([(
                "my_thing".to_string(),
                codewhale_runtime::config::ProviderConfig {
                    kind: Some("openai-compatible".to_string()),
                    base_url: Some("https://api.example.com/v1".to_string()),
                    model: Some("vendor/model".to_string()),
                    ..Default::default()
                },
            )]),
            ..Default::default()
        });
        let mut picker = ProviderPickerView::new(ProviderKind::Custom, &config);
        picker.selected_idx = picker
            .rows
            .iter()
            .position(|row| row.provider_id == "my_thing")
            .expect("the custom row");
        picker.enter_key_entry();
        assert!(matches!(
            picker.handle_key(open_page_key()),
            ViewAction::None
        ));
        assert!(!screen(&picker, 80, 24).contains("Ctrl+G"));
        assert!(picker.key_page_hitbox.borrow().is_none());
    }

    #[test]
    fn a_route_with_its_own_page_opens_that_page() {
        let _env = lock_test_env();
        let config = Config::default();
        for (provider, base_url, page) in [
            (
                ProviderKind::Moonshot,
                codewhale_config::descriptors::defaults::DEFAULT_KIMI_CODE_BASE_URL,
                "https://www.kimi.com/code/console",
            ),
            (
                ProviderKind::Ollama,
                "https://ollama.com/v1",
                "https://ollama.com/settings/keys",
            ),
        ] {
            let mut picker = key_screen(&config, provider);
            picker.pending_base_url = Some(base_url.to_string());
            assert_eq!(
                requested_page(picker.request_key_page()).as_deref(),
                Some(page)
            );
        }
    }

    #[test]
    fn the_page_line_says_what_happened_and_keeps_the_address() {
        let _env = lock_test_env();
        let _key = EnvVarGuard::remove("OPENROUTER_API_KEY");
        let mut picker = key_screen(&Config::default(), ProviderKind::Openrouter);
        for (opened, words) in [
            (true, "in your browser"),
            (false, "Can't open a browser here"),
        ] {
            picker.note_key_page(opened);
            let text = screen(&picker, 120, 32);
            assert!(text.contains(words), "{text}");
            assert!(
                text.contains("https://openrouter.ai/settings/keys"),
                "{text}"
            );
        }
    }

    #[tokio::test]
    async fn esc_stops_the_check_and_keeps_the_typed_key() {
        let _env = lock_test_env();
        let _key = EnvVarGuard::remove("OPENROUTER_API_KEY");
        let mut picker = key_screen(&Config::default(), ProviderKind::Openrouter);
        picker.handle_paste("fixture-typed-key");
        assert!(matches!(
            picker.handle_key(press(KeyCode::Enter)),
            ViewAction::Emit(ViewEvent::ProviderPickerApiKeySubmitted { .. })
        ));
        let task = tokio::spawn(std::future::pending::<()>());
        picker.watch_key_check(task.abort_handle(), true);

        let text = screen(&picker, 80, 24);
        assert!(text.contains("Checking your key with OpenRouter"), "{text}");
        assert!(text.contains("Esc to cancel"), "{text}");
        assert!(!text.contains("fixture-typed-key"), "{text}");
        picker.handle_paste("more");
        assert!(matches!(
            picker.handle_key(press(KeyCode::Enter)),
            ViewAction::None
        ));

        picker.handle_key(press(KeyCode::Esc));
        assert!(task.await.expect_err("the check is stopped").is_cancelled());
        assert_eq!(picker.key_check_id(), None);
        assert_eq!(picker.stage, Stage::KeyEntry);
        assert_eq!(picker.api_key_input, "fixture-typed-key");

        picker.handle_key(press(KeyCode::Esc));
        assert_eq!(picker.stage, Stage::KeySourceChoice);
        assert_eq!(picker.api_key_input, "fixture-typed-key");
        picker.handle_key(press(KeyCode::Esc));
        assert_eq!(picker.stage, Stage::List);
        assert!(picker.api_key_input.is_empty());
    }

    #[test]
    fn first_run_setup_stays_first_run_after_the_check() {
        let _env = lock_test_env();
        let _key = EnvVarGuard::remove("OPENROUTER_API_KEY");
        let config = Config::default();
        let identity = config.test_identity_for_kind(ProviderKind::Openrouter);
        let mut picker =
            ProviderPickerView::new_for_onboarding(ProviderKind::Deepseek, None, &config, None);
        picker.selected_idx = picker
            .rows
            .iter()
            .position(|row| row.identity.as_ref() == Some(&identity))
            .expect("OpenRouter has a row");
        picker.enter_key_entry();
        picker.handle_paste("fixture-typed-key");
        picker.handle_key(press(KeyCode::Enter));
        let id = picker.key_check_id();
        assert!(id.is_some());
        let mut views = crate::tui::views::ViewStack::new();
        views.push(picker);

        let next = ProviderPickerView::new_for_model_pick_after_validation(
            ProviderKind::Deepseek,
            &identity,
            &config,
            None,
            "fixture-typed-key".to_string(),
            None,
        )
        .expect("OpenRouter has a row");
        assert!(!next.setup_mode && !next.onboarding_mode);
        views.finish_key_check(id, next);
        let shown = views.top_provider_picker().expect("the picker stays open");
        assert_eq!(shown.stage, Stage::ModelPick);
        assert!(shown.setup_mode && shown.onboarding_mode);
    }
}
