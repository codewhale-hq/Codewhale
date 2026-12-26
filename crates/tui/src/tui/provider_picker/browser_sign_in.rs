use super::*;
use crate::tui::views::setup_window::{SetupField, SetupText, SetupWindow, Tone};
use codewhale_runtime::credentials::CredentialSource;
use codewhale_runtime::oauth::key_sign_in::{
    KeySignInAttempt, KeySignInFailure, KeySignInPasteRefusal, KeySignInSpec, KeySignInStep,
    SignedInKey, key_sign_in_spec,
};

const MASKED_PASTE_WIDTH: usize = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum KeySource {
    Paste,
    Browser,
}

pub(super) struct BrowserSignIn {
    attempt: Option<KeySignInAttempt>,
    paste_open: bool,
    paste_first: bool,
    pasted: String,
    getting_key: bool,
    problem: Option<MessageId>,
}

impl BrowserSignIn {
    fn waiting(attempt: KeySignInAttempt) -> Self {
        Self {
            paste_open: !attempt.waits_for_browser(),
            paste_first: !attempt.waits_for_browser(),
            attempt: Some(attempt),
            pasted: String::new(),
            getting_key: false,
            problem: None,
        }
    }

    fn ended(failure: KeySignInFailure) -> Self {
        Self {
            attempt: None,
            paste_open: false,
            paste_first: false,
            pasted: String::new(),
            getting_key: false,
            problem: Some(match failure {
                KeySignInFailure::Declined => MessageId::BrowserSignInDeclined,
                KeySignInFailure::Refused => MessageId::BrowserSignInRefused,
                KeySignInFailure::TimedOut => MessageId::BrowserSignInTimedOut,
                KeySignInFailure::CodeRejected => MessageId::BrowserSignInCodeRejected,
                KeySignInFailure::NoKey => MessageId::BrowserSignInNoKey,
                KeySignInFailure::CannotWait => MessageId::BrowserSignInCannotWait,
            }),
        }
    }

    fn add_pasted(&mut self, text: &str) {
        self.pasted
            .extend(text.chars().filter(|c| !c.is_whitespace()));
        self.problem = None;
    }

    fn submit_pasted(&mut self) {
        let Some(attempt) = self.attempt.as_mut() else {
            return;
        };
        self.problem = match attempt.paste(&self.pasted) {
            Ok(()) => {
                self.getting_key = true;
                None
            }
            Err(KeySignInPasteRefusal::Empty) => None,
            Err(KeySignInPasteRefusal::NotThisSignIn) => Some(MessageId::BrowserSignInWrongAddress),
            Err(KeySignInPasteRefusal::WholeAddressNeeded) => {
                Some(MessageId::BrowserSignInWholeAddress)
            }
        };
        self.pasted.clear();
    }
}

impl ProviderPickerView {
    fn selected_key_sign_in(&self) -> Option<(&'static KeySignInSpec, bool)> {
        let identity = self.selected_identity()?;
        if identity.key.as_str() != identity.provider.as_str() {
            return None;
        }
        let spec = key_sign_in_spec(identity.provider)?;
        Some((
            spec,
            self.route_config.provider_uses_custom_endpoint(&identity),
        ))
    }

    pub(super) fn browser_sign_in_spec(&self) -> Option<&'static KeySignInSpec> {
        self.selected_key_sign_in()
            .and_then(|(spec, own_address)| (!own_address).then_some(spec))
    }

    pub(super) fn own_address_blocks_browser_sign_in(&self) -> bool {
        self.selected_key_sign_in()
            .is_some_and(|(_, own_address)| own_address)
    }

    #[must_use]
    pub(crate) fn asking_how_to_connect(
        mut self,
        target: Option<&codewhale_config::ProviderId>,
    ) -> Self {
        let on_target = target.is_some_and(|target| {
            self.selected_identity()
                .is_some_and(|identity| identity.key.as_str() == target.as_str())
        });
        if on_target && self.stage == Stage::List && self.selected_key_sign_in().is_some() {
            self.begin_setup();
        }
        self
    }

    pub(super) fn enter_key_source_choice(&mut self) {
        self.enter_key_entry();
        self.key_source = KeySource::Paste;
        self.key_env_var = self.environment_key_var();
        self.stage = Stage::KeySourceChoice;
    }

    pub(super) fn back_to_key_source_choice(&mut self) {
        self.browser_sign_in = None;
        self.key_page_opened = None;
        self.key_entry_error = None;
        self.stage = Stage::KeySourceChoice;
    }

    fn enter_key_entry_with_draft(&mut self) {
        let draft = std::mem::take(&mut self.api_key_input);
        let from_browser = self.key_from_browser;
        let narrower_scope = self.key_has_narrower_scope;
        self.enter_key_entry();
        self.api_key_input = draft;
        self.key_from_browser = from_browser;
        self.key_has_narrower_scope = narrower_scope;
    }

    pub(super) fn paste_on_key_source(&mut self, text: &str) {
        let key: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        if !key.is_empty() {
            self.enter_key_entry();
            self.api_key_input = key;
        }
    }

    pub(super) fn handle_key_source_key(&mut self, key: KeyEvent) -> ViewAction {
        match key.code {
            KeyCode::Esc => {
                self.enter_key_entry();
                self.stage = Stage::List;
            }
            KeyCode::Up | KeyCode::Down => {
                self.key_source = match self.key_source {
                    KeySource::Paste => KeySource::Browser,
                    KeySource::Browser => KeySource::Paste,
                };
            }
            KeyCode::Char('1') => self.key_source = KeySource::Paste,
            KeyCode::Char('2') => self.key_source = KeySource::Browser,
            KeyCode::Enter => match self.key_source {
                KeySource::Paste => self.enter_key_entry_with_draft(),
                KeySource::Browser => return self.start_browser_sign_in(),
            },
            _ => {}
        }
        ViewAction::None
    }

    fn start_browser_sign_in(&mut self) -> ViewAction {
        let Some(spec) = self.browser_sign_in_spec() else {
            return ViewAction::None;
        };
        self.stage = Stage::BrowserSignIn;
        match KeySignInAttempt::start(spec) {
            Ok(attempt) => {
                let id = attempt.id();
                self.browser_sign_in = Some(BrowserSignIn::waiting(attempt));
                ViewAction::Emit(ViewEvent::ProviderPickerBrowserSignInRequested { attempt: id })
            }
            Err(failure) => {
                self.browser_sign_in = Some(BrowserSignIn::ended(failure));
                ViewAction::None
            }
        }
    }

    pub(super) fn poll_browser_sign_in(&mut self) -> ViewAction {
        let step = self
            .browser_sign_in
            .as_ref()
            .and_then(|sign_in| sign_in.attempt.as_ref())
            .and_then(KeySignInAttempt::next_step);
        match step {
            None => ViewAction::None,
            Some(KeySignInStep::GettingKey) => {
                if let Some(sign_in) = self.browser_sign_in.as_mut() {
                    sign_in.getting_key = true;
                    sign_in.problem = None;
                }
                ViewAction::Redraw
            }
            Some(KeySignInStep::Finished(Ok(key))) => self.check_signed_in_key(key),
            Some(KeySignInStep::Finished(Err(failure))) => {
                self.browser_sign_in = Some(BrowserSignIn::ended(failure));
                ViewAction::Redraw
            }
        }
    }

    fn check_signed_in_key(&mut self, key: SignedInKey) -> ViewAction {
        let narrower_scope = key.narrower_scope();
        self.check_browser_key(key.into_key(), narrower_scope)
    }

    pub(crate) fn check_browser_key(&mut self, key: String, narrower_scope: bool) -> ViewAction {
        self.enter_key_entry();
        self.key_from_browser = true;
        self.key_has_narrower_scope = narrower_scope;
        self.api_key_input = key;
        self.check_typed_key()
    }

    pub(crate) fn key_came_from_browser(&self) -> bool {
        self.key_from_browser
    }

    fn sign_in_attempt(&self, attempt: u64) -> Option<&KeySignInAttempt> {
        self.browser_sign_in
            .as_ref()?
            .attempt
            .as_ref()
            .filter(|running| running.id() == attempt)
    }

    pub(crate) fn sign_in_page(&self, attempt: u64) -> Option<(String, bool)> {
        let paste_open = self.browser_sign_in.as_ref()?.paste_open;
        let running = self.sign_in_attempt(attempt)?;
        Some((
            running.link(paste_open).to_string(),
            running.may_open_browser(),
        ))
    }

    pub(crate) fn note_sign_in_page(&mut self, attempt: u64, opened: bool) {
        if !opened
            && self.sign_in_attempt(attempt).is_some()
            && let Some(sign_in) = self.browser_sign_in.as_mut()
            && !sign_in.paste_open
        {
            sign_in.paste_open = true;
            sign_in.paste_first = true;
        }
    }

    pub(super) fn paste_on_browser_sign_in(&mut self, text: &str) {
        if let Some(sign_in) = self.browser_sign_in.as_mut()
            && sign_in.attempt.is_some()
            && !sign_in.getting_key
        {
            sign_in.paste_open = true;
            sign_in.add_pasted(text);
        }
    }

    fn open_sign_in_page_again(&self) -> ViewAction {
        self.browser_sign_in
            .as_ref()
            .and_then(|sign_in| sign_in.attempt.as_ref())
            .map_or(ViewAction::None, |attempt| {
                ViewAction::Emit(ViewEvent::ProviderPickerBrowserSignInRequested {
                    attempt: attempt.id(),
                })
            })
    }

    fn copy_sign_in_link(&self) -> ViewAction {
        self.browser_sign_in
            .as_ref()
            .and_then(|sign_in| {
                let attempt = sign_in.attempt.as_ref()?;
                Some(attempt.link(sign_in.paste_open).to_string())
            })
            .map_or(ViewAction::None, |text| {
                ViewAction::Emit(ViewEvent::CopyToClipboard {
                    text,
                    label: self.tr(MessageId::AccountLoginLink).into_owned(),
                })
            })
    }

    pub(super) fn click_sign_in_link(&self, mouse: MouseEvent) -> ViewAction {
        let hit = self
            .key_page_hitbox
            .borrow()
            .is_some_and(|rect| rect.contains((mouse.column, mouse.row).into()));
        if hit {
            self.open_sign_in_page_again()
        } else {
            ViewAction::None
        }
    }

    pub(super) fn handle_browser_sign_in_key(&mut self, key: KeyEvent) -> ViewAction {
        let Some(sign_in) = self.browser_sign_in.as_mut() else {
            self.back_to_key_source_choice();
            return ViewAction::None;
        };
        if key.code == KeyCode::Esc {
            if sign_in.paste_open && !sign_in.paste_first && !sign_in.getting_key {
                sign_in.paste_open = false;
                sign_in.pasted.clear();
                sign_in.problem = None;
            } else {
                self.back_to_key_source_choice();
            }
            return ViewAction::None;
        }
        if sign_in.attempt.is_none() {
            return if key.code == KeyCode::Enter {
                self.start_browser_sign_in()
            } else {
                ViewAction::None
            };
        }
        if sign_in.getting_key {
            return ViewAction::None;
        }
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let plain = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER);
        match key.code {
            KeyCode::Char('g') if control => self.open_sign_in_page_again(),
            KeyCode::Char('y') if control => self.copy_sign_in_link(),
            KeyCode::Enter if sign_in.paste_open => {
                sign_in.submit_pasted();
                ViewAction::None
            }
            KeyCode::Backspace if sign_in.paste_open => {
                sign_in.pasted.pop();
                sign_in.problem = None;
                ViewAction::None
            }
            KeyCode::Char('h') if control && sign_in.paste_open => {
                sign_in.pasted.pop();
                sign_in.problem = None;
                ViewAction::None
            }
            KeyCode::Char(c) if plain && sign_in.paste_open => {
                sign_in.add_pasted(c.encode_utf8(&mut [0; 4]));
                ViewAction::None
            }
            KeyCode::Char(c) if plain && c.eq_ignore_ascii_case(&'o') => {
                self.open_sign_in_page_again()
            }
            KeyCode::Char(c) if plain && c.eq_ignore_ascii_case(&'c') => self.copy_sign_in_link(),
            KeyCode::Char(c) if plain && c.eq_ignore_ascii_case(&'p') => {
                sign_in.paste_open = true;
                sign_in.problem = None;
                ViewAction::None
            }
            _ => ViewAction::None,
        }
    }

    fn environment_key_var(&self) -> Option<String> {
        let identity = self.selected_identity()?;
        match codewhale_runtime::config::resolve_credential_source(&self.route_config, &identity)
            .source
        {
            CredentialSource::AmbientEnv { var } | CredentialSource::ProviderConfigEnv { var } => {
                Some(var)
            }
            _ => None,
        }
    }

    pub(super) fn existing_key_note(&self) -> Option<String> {
        if let Some(var) = &self.key_env_var {
            return Some(
                self.for_provider(MessageId::KeySourceEnvironmentWins)
                    .replace("{var}", var),
            );
        }
        self.has_saved_credential()
            .then(|| self.for_provider(MessageId::KeySourceReplaces))
    }

    fn browser_sign_in_actions(&self, sign_in: &BrowserSignIn) -> Vec<ActionHint> {
        let back = ActionHint::new("Esc", self.tr(MessageId::SetupActionBack));
        let Some(attempt) = &sign_in.attempt else {
            return vec![
                ActionHint::new("Enter", self.tr(MessageId::SetupActionRetry)),
                back,
            ];
        };
        if sign_in.getting_key {
            return vec![ActionHint::new(
                "Esc",
                self.tr(MessageId::SetupActionCancel),
            )];
        }
        let copy = self.tr(MessageId::AccountLoginCopyLink);
        if sign_in.paste_open {
            return vec![
                ActionHint::new("Enter", self.tr(MessageId::SetupActionContinue)),
                ActionHint::new("Ctrl+Y", copy),
                back,
            ];
        }
        let paste = if attempt.takes_code() {
            MessageId::BrowserSignInPasteCode
        } else {
            MessageId::BrowserSignInPasteAddress
        };
        vec![
            ActionHint::new("O", self.tr(MessageId::BrowserSignInOpenAgain)),
            ActionHint::new("C", copy),
            ActionHint::new("P", self.tr(paste)),
            back,
        ]
    }

    fn pasted_field(&self, sign_in: &BrowserSignIn, takes_code: bool) -> SetupField {
        SetupField {
            mark: self
                .tr(if takes_code {
                    MessageId::BrowserSignInCodeLabel
                } else {
                    MessageId::BrowserSignInAddressLabel
                })
                .into_owned(),
            typed: "*".repeat(sign_in.pasted.chars().count().min(MASKED_PASTE_WIDTH)),
            resting: String::new(),
            resting_tone: Tone::Muted,
            aside: String::new(),
            refused: sign_in.problem.is_some(),
        }
    }

    pub(super) fn browser_sign_in_window(&self) -> Option<SetupWindow> {
        let sign_in = self.browser_sign_in.as_ref()?;
        let mut window =
            SetupWindow::new(self.for_provider(MessageId::KeyEntryTitle)).aside(self.key_step(1));
        window.notice(self.problem_notice());
        window.actions(self.browser_sign_in_actions(sign_in));
        let waiting = sign_in.attempt.as_ref().filter(|_| !sign_in.getting_key);
        if let Some(attempt) = waiting.filter(|_| sign_in.paste_open) {
            window.field(self.pasted_field(sign_in, attempt.takes_code()));
        }
        if let Some(problem) = sign_in.problem {
            window.text(SetupText::problem(self.for_provider(problem)));
        }
        if sign_in.attempt.is_some() && sign_in.getting_key {
            window.text(self.busy_text(self.for_provider(MessageId::BrowserSignInGettingKey)));
        }
        let Some(attempt) = waiting else {
            return Some(window);
        };
        window.text(match (sign_in.paste_open, attempt.takes_code()) {
            (false, _) => self.busy_text(self.for_provider(MessageId::BrowserSignInWaiting)),
            (true, true) => SetupText::new(
                Tone::Normal,
                self.for_provider(MessageId::BrowserSignInOpenForCode),
            ),
            (true, false) => SetupText::new(
                Tone::Normal,
                self.for_provider(MessageId::BrowserSignInOpenForAddress),
            ),
        });
        window.gap();
        window.text(SetupText::new(Tone::Accent, attempt.link(sign_in.paste_open)).link());
        window.gap();
        window.text(
            SetupText::new(
                Tone::Muted,
                self.existing_key_note()
                    .unwrap_or_else(|| self.tr(MessageId::KeyEntryWillStore).into_owned()),
            )
            .if_room(),
        );
        Some(window)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{EnvVarGuard, TestEnvLock, lock_test_env};
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::time::{Duration, Instant};

    const ISSUED_KEY: &str = "sk-orca-fixture-issued-key";

    struct Desk {
        _vars: Vec<EnvVarGuard>,
        _dir: tempfile::TempDir,
        _lock: TestEnvLock,
    }

    impl Desk {
        fn new(auth_base: &str) -> Self {
            let lock = lock_test_env();
            let dir = tempfile::tempdir().expect("home");
            let mut vars = vec![
                EnvVarGuard::set("CODEWHALE_HOME", dir.path()),
                EnvVarGuard::set("ORCA_AUTH_BASE_URL", auth_base),
            ];
            vars.extend(
                [
                    "ORCAROUTER_API_KEY",
                    "ORCAROUTER_BASE_URL",
                    "ORCA_BASE_URL",
                    "OPENROUTER_API_KEY",
                    "OPENROUTER_BASE_URL",
                    "CODEWHALE_ORCAROUTER_OAUTH_NO_BROWSER",
                ]
                .map(EnvVarGuard::remove),
            );
            Self {
                _vars: vars,
                _dir: dir,
                _lock: lock,
            }
        }
    }

    fn read_request(stream: &mut TcpStream) -> String {
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        let mut seen = Vec::new();
        let mut chunk = [0u8; 2048];
        loop {
            let text = String::from_utf8_lossy(&seen).into_owned();
            if let Some((head, body)) = text.split_once("\r\n\r\n") {
                let wanted = head
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())?
                    })
                    .unwrap_or(0);
                if body.len() >= wanted {
                    return text;
                }
            }
            match stream.read(&mut chunk) {
                Ok(read) if read > 0 => seen.extend_from_slice(&chunk[..read]),
                _ => return text,
            }
        }
    }

    fn key_server(body: &'static str) -> String {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("fake server");
        let base = format!("http://{}", listener.local_addr().expect("address"));
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let _ = read_request(&mut stream);
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        base
    }

    fn press(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn screen(picker: &ProviderPickerView) -> String {
        let area = Rect::new(0, 0, 120, 32);
        let mut buf = Buffer::empty(area);
        picker.render(area, &mut buf);
        (0..area.height)
            .map(|y| {
                (0..area.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
            .replace('\u{2502}', " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn choice(config: &Config, provider: ProviderKind) -> ProviderPickerView {
        ProviderPickerView::new_for_missing_auth(
            ProviderKind::Deepseek,
            &config.test_identity_for_kind(provider),
            config,
            None,
        )
        .expect("the provider has a row")
    }

    fn with_provider(
        provider: ProviderKind,
        entry: codewhale_runtime::config::ProviderConfig,
    ) -> Config {
        let mut providers = codewhale_runtime::config::ProvidersConfig::default();
        match provider {
            ProviderKind::Orcarouter => providers.orcarouter = entry,
            ProviderKind::Openrouter => providers.openrouter = entry,
            other => panic!("no fixture for {other:?}"),
        }
        let mut config = Config::default();
        config.providers = Some(providers);
        config
    }

    fn sign_in(picker: &mut ProviderPickerView) -> u64 {
        picker.handle_key(press(KeyCode::Char('2')));
        match picker.handle_key(press(KeyCode::Enter)) {
            ViewAction::Emit(ViewEvent::ProviderPickerBrowserSignInRequested { attempt }) => {
                attempt
            }
            other => panic!("the browser choice asks for the page, got {other:?}"),
        }
    }

    fn part(link: &str, name: &str) -> String {
        link.split(['?', '&'])
            .find_map(|part| part.strip_prefix(name)?.strip_prefix('='))
            .unwrap_or_else(|| panic!("{name} is in the link"))
            .replace("%3A", ":")
            .replace("%2F", "/")
    }

    fn last_page(picker: &ProviderPickerView, attempt: u64, query: &str) -> String {
        let (link, _) = picker.sign_in_page(attempt).expect("the attempt is open");
        format!("{}?{query}", part(&link, "callback_url"))
    }

    fn approved(picker: &ProviderPickerView, attempt: u64) -> String {
        let (link, _) = picker.sign_in_page(attempt).expect("the attempt is open");
        last_page(
            picker,
            attempt,
            &format!("code=fixture-code&state={}", part(&link, "state")),
        )
    }

    fn visit(address: &str) {
        let rest = address.strip_prefix("http://").expect("a local address");
        let (host, path) = rest.split_once('/').expect("a path");
        let mut stream = TcpStream::connect(host).expect("Codewhale listens");
        write!(stream, "GET /{path} HTTP/1.1\r\nhost: {host}\r\n\r\n").expect("request");
        let mut page = String::new();
        stream.read_to_string(&mut page).expect("a page");
        assert!(!page.contains("fixture-code"), "{page}");
    }

    fn wait_for(
        picker: &mut ProviderPickerView,
        done: impl Fn(&ProviderPickerView, &ViewAction) -> bool,
    ) -> ViewAction {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let action = picker.tick();
            if done(picker, &action) {
                return action;
            }
            assert!(Instant::now() < deadline, "the sign-in never moved on");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn ended(picker: &ProviderPickerView, _: &ViewAction) -> bool {
        picker
            .browser_sign_in
            .as_ref()
            .is_some_and(|sign_in| sign_in.attempt.is_none())
    }

    #[test]
    fn both_ways_to_connect_sit_side_by_side() {
        let _desk = Desk::new("http://127.0.0.1:9");
        let config = Config::default();
        for spec in codewhale_runtime::oauth::key_sign_in::key_sign_in_specs() {
            let picker = choice(&config, spec.provider);
            let name = spec.provider.provider().display_name();
            assert_eq!(picker.stage, Stage::KeySourceChoice);
            assert_eq!(picker.key_source, KeySource::Paste);
            let text = screen(&picker);
            let question = format!("How do you want to connect {name}?");
            for words in [
                question.as_str(),
                "1 Paste a key",
                "2 Sign in with your browser",
                "Your key is stored on this computer.",
            ] {
                assert!(text.contains(words), "{words}: {text}");
            }
        }
    }

    #[test]
    fn approving_in_the_browser_sends_the_key_to_the_usual_check() {
        let _desk = Desk::new(&key_server(
            r#"{"key":"sk-orca-fixture-issued-key","scope":"api"}"#,
        ));
        let config = Config::default();
        let mut picker = choice(&config, ProviderKind::Orcarouter);
        let attempt = sign_in(&mut picker);
        picker.note_sign_in_page(attempt, true);
        let text = screen(&picker);
        assert!(text.contains("Approve Codewhale in your browser"), "{text}");
        assert!(!text.contains("Page address:"), "{text}");
        visit(&approved(&picker, attempt));
        let action = wait_for(&mut picker, |_, action| {
            matches!(action, ViewAction::Emit(_))
        });
        let ViewAction::Emit(ViewEvent::ProviderPickerApiKeySubmitted {
            identity, api_key, ..
        }) = action
        else {
            panic!("the key goes to the check");
        };
        assert_eq!(identity.provider, ProviderKind::Orcarouter);
        assert_eq!(api_key, ISSUED_KEY);
        assert_eq!(picker.stage, Stage::KeyEntry);
        assert!(picker.key_check_id().is_some() && picker.key_came_from_browser());
        assert!(!picker.key_has_narrower_scope);
        assert!(picker.sign_in_page(attempt).is_none());
        let text = screen(&picker);
        assert!(!text.contains("issued"), "{text}");
        assert!(text.contains("****"), "{text}");
    }

    #[test]
    fn a_key_with_fewer_permissions_is_kept_with_a_note() {
        let _desk = Desk::new(&key_server(
            r#"{"key":"sk-orca-fixture-issued-key","scope":"read"}"#,
        ));
        let config = Config::default();
        let mut picker = choice(&config, ProviderKind::Orcarouter);
        let attempt = sign_in(&mut picker);
        visit(&approved(&picker, attempt));
        wait_for(&mut picker, |_, action| {
            matches!(action, ViewAction::Emit(_))
        });
        assert!(picker.key_has_narrower_scope);
        let mut next = ProviderPickerView::new_for_model_pick_after_validation(
            ProviderKind::Deepseek,
            &config.test_identity_for_kind(ProviderKind::Orcarouter),
            &config,
            None,
            ISSUED_KEY.to_string(),
            None,
        )
        .expect("OrcaRouter has a row");
        next.continue_from(&picker);
        assert!(screen(&next).contains("fewer permissions"));
    }

    #[test]
    fn editing_a_browser_key_starts_a_new_one() {
        let _desk = Desk::new("http://127.0.0.1:9");
        let config = Config::default();
        for (edit, left) in [
            (press(KeyCode::Backspace), ""),
            (press(KeyCode::Char('x')), "x"),
        ] {
            let mut picker = choice(&config, ProviderKind::Orcarouter);
            picker.check_browser_key(ISSUED_KEY.to_string(), false);
            picker.fail_key_check("refused".to_string(), true);
            assert_eq!(picker.api_key_input, ISSUED_KEY);
            picker.handle_key(edit);
            assert_eq!(picker.api_key_input, left);
            assert!(!picker.key_came_from_browser());
        }
        let mut picker = choice(&config, ProviderKind::Orcarouter);
        picker.check_browser_key(ISSUED_KEY.to_string(), false);
        picker.fail_key_check("refused".to_string(), true);
        assert!(picker.handle_paste("another-key"));
        assert_eq!(picker.api_key_input, "another-key");
    }

    #[test]
    fn saying_no_changes_nothing_and_offers_another_try() {
        let _desk = Desk::new("http://127.0.0.1:9");
        let config = Config::default();
        let mut picker = choice(&config, ProviderKind::Orcarouter);
        let first = sign_in(&mut picker);
        let (link, _) = picker.sign_in_page(first).expect("the attempt is open");
        visit(&last_page(
            &picker,
            first,
            &format!("error=access_denied&state={}", part(&link, "state")),
        ));
        wait_for(&mut picker, ended);
        let text = screen(&picker);
        assert!(text.contains("You said no in the browser"), "{text}");
        assert!(text.contains("retry"), "{text}");
        assert!(picker.api_key_input.is_empty());

        let ViewAction::Emit(ViewEvent::ProviderPickerBrowserSignInRequested { attempt }) =
            picker.handle_key(press(KeyCode::Enter))
        else {
            panic!("Enter starts again");
        };
        assert_ne!(attempt, first);
        assert!(picker.sign_in_page(first).is_none());
        assert!(picker.sign_in_page(attempt).is_some());
    }

    #[test]
    fn one_field_takes_the_address_and_never_shows_it() {
        let _desk = Desk::new(&key_server(r#"{"key":"sk-orca-fixture-issued-key"}"#));
        let config = Config::default();
        let mut picker = choice(&config, ProviderKind::Orcarouter);
        let attempt = sign_in(&mut picker);
        picker.note_sign_in_page(attempt, false);
        let text = screen(&picker);
        assert!(text.contains("Page address:"), "{text}");
        assert!(text.contains("does not load"), "{text}");

        for (pasted, problem) in [
            ("fixture-code", "A code is not enough here"),
            (
                "http://127.0.0.1:9/callback?code=fixture-code&state=other",
                "not from this sign-in",
            ),
        ] {
            assert!(picker.handle_paste(pasted));
            let text = screen(&picker);
            assert!(!text.contains("fixture-code"), "{text}");
            assert!(text.contains("****"), "{text}");
            picker.handle_key(press(KeyCode::Enter));
            assert!(screen(&picker).contains(problem), "{problem}");
        }

        let address = approved(&picker, attempt);
        assert!(picker.handle_paste(&format!("  {address}\n")));
        picker.handle_key(press(KeyCode::Enter));
        assert!(screen(&picker).contains("Getting your key from OrcaRouter"));
        wait_for(&mut picker, |_, action| {
            matches!(action, ViewAction::Emit(_))
        });
        assert_eq!(picker.api_key_input, ISSUED_KEY);
    }

    #[test]
    fn escape_walks_back_one_step_at_a_time() {
        let _desk = Desk::new("http://127.0.0.1:9");
        let config = Config::default();
        let mut picker = choice(&config, ProviderKind::Orcarouter);
        assert!(picker.handle_paste("fixture-pasted-key\n"));
        assert_eq!(picker.stage, Stage::KeyEntry);
        assert_eq!(picker.api_key_input, "fixture-pasted-key");
        picker.handle_key(press(KeyCode::Esc));
        assert_eq!(picker.stage, Stage::KeySourceChoice);
        picker.handle_key(press(KeyCode::Enter));
        assert_eq!(picker.stage, Stage::KeyEntry);
        assert_eq!(picker.api_key_input, "fixture-pasted-key");

        picker.handle_key(press(KeyCode::Esc));
        let attempt = sign_in(&mut picker);
        picker.handle_key(press(KeyCode::Char('p')));
        picker.handle_paste("half a code");
        picker.handle_key(press(KeyCode::Esc));
        assert_eq!(picker.stage, Stage::BrowserSignIn);
        assert!(picker.sign_in_page(attempt).is_some());
        picker.handle_key(press(KeyCode::Esc));
        assert_eq!(picker.stage, Stage::KeySourceChoice);
        assert!(picker.sign_in_page(attempt).is_none());
        assert_eq!(picker.api_key_input, "fixture-pasted-key");
        assert!(matches!(picker.tick(), ViewAction::None));
        picker.handle_key(press(KeyCode::Esc));
        assert_eq!(picker.stage, Stage::List);
        assert!(picker.api_key_input.is_empty());
    }

    #[test]
    fn without_a_browser_escape_leaves_the_paste_field_for_the_choice() {
        let _desk = Desk::new("http://127.0.0.1:9");
        let config = Config::default();
        let mut picker = choice(&config, ProviderKind::Openrouter);
        let attempt = sign_in(&mut picker);
        let (link, may_open) = picker.sign_in_page(attempt).expect("the attempt is open");
        assert!(may_open && link.contains("callback_url="), "{link}");
        picker.note_sign_in_page(attempt, false);
        let (link, _) = picker.sign_in_page(attempt).expect("the attempt is open");
        assert!(!link.contains("callback_url="), "{link}");
        let text = screen(&picker);
        assert!(text.contains("Code:"), "{text}");
        assert!(text.contains("on any device"), "{text}");
        picker.handle_key(press(KeyCode::Esc));
        assert_eq!(picker.stage, Stage::KeySourceChoice);
        assert!(picker.sign_in_page(attempt).is_none());
    }

    #[test]
    fn a_key_with_an_unusual_start_gets_a_hint_and_is_still_sent() {
        let _desk = Desk::new("http://127.0.0.1:9");
        let config = Config::default();
        let mut picker = choice(&config, ProviderKind::Orcarouter);
        picker.handle_paste("another-kind-of-key");
        let text = screen(&picker);
        assert!(text.contains("often start with sk-orca-"), "{text}");
        assert!(matches!(
            picker.handle_key(press(KeyCode::Enter)),
            ViewAction::Emit(ViewEvent::ProviderPickerApiKeySubmitted { api_key, .. })
                if api_key == "another-kind-of-key"
        ));
    }

    #[test]
    fn a_key_that_is_already_there_is_named_before_the_browser_opens() {
        let _desk = Desk::new("http://127.0.0.1:9");
        let saved = with_provider(
            ProviderKind::Orcarouter,
            codewhale_runtime::config::ProviderConfig {
                api_key: Some("fixture-saved-key".to_string()),
                ..Default::default()
            },
        );
        let text = screen(&choice(&saved, ProviderKind::Orcarouter));
        assert!(text.contains("Until then, nothing changes."), "{text}");

        let _key = EnvVarGuard::set("ORCAROUTER_API_KEY", "fixture-environment-key");
        let mut picker = choice(&saved, ProviderKind::Orcarouter);
        let text = screen(&picker);
        assert!(text.contains("ORCAROUTER_API_KEY"), "{text}");
        assert!(text.contains("still wins"), "{text}");
        sign_in(&mut picker);
        let text = screen(&picker);
        assert!(text.contains("ORCAROUTER_API_KEY"), "{text}");
    }

    #[test]
    fn a_custom_address_offers_only_paste_and_says_why() {
        let _desk = Desk::new("http://127.0.0.1:9");
        for provider in [ProviderKind::Orcarouter, ProviderKind::Openrouter] {
            let config = with_provider(
                provider,
                codewhale_runtime::config::ProviderConfig {
                    base_url: Some("https://relay.example.com/v1".to_string()),
                    ..Default::default()
                },
            );
            let mut picker = choice(&config, provider);
            assert_eq!(picker.stage, Stage::KeyEntry);
            let text = screen(&picker);
            assert!(text.contains("so browser sign-in is off"), "{text}");
            picker.handle_paste("another-kind-of-key");
            assert!(!screen(&picker).contains("often start with"));
            picker.handle_key(press(KeyCode::Esc));
            assert_eq!(picker.stage, Stage::List);
        }
    }

    #[test]
    fn asking_for_a_connected_provider_offers_sign_in_again() {
        let _desk = Desk::new("http://127.0.0.1:9");
        let saved = with_provider(
            ProviderKind::Orcarouter,
            codewhale_runtime::config::ProviderConfig {
                api_key: Some("fixture-saved-key".to_string()),
                ..Default::default()
            },
        );
        let target = codewhale_config::ProviderId::from("orcarouter");
        let open = || {
            ProviderPickerView::new_for_setup(
                ProviderKind::Deepseek,
                Some(target.clone()),
                &saved,
                None,
            )
        };
        assert_eq!(open().stage, Stage::List);
        assert_eq!(open().asking_how_to_connect(None).stage, Stage::List);
        assert_eq!(
            open().asking_how_to_connect(Some(&target)).stage,
            Stage::KeySourceChoice
        );
    }
}
