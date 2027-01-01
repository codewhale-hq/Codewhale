//! Native Rex terminal integration (OSC 7501 status and OSC 7577 resume).
//!
//! Active only when `REX_BLOCK` is set in the process environment. Outside
//! Rex every entry point is a no-op so terminal output is unchanged.

use std::fmt;
use std::io::Write;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use sha2::{Digest, Sha256};

use crate::tui::app::App;
use crate::tui::underwater::ShellPhase;
use crate::tui::views::ModalKind;

const APP_ID: &str = "codewhale";
const OSC7577_MAX_BYTES: usize = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockedKind {
    Permission,
    Question,
}

impl BlockedKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Permission => "permission",
            Self::Question => "question",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RexStatus {
    Idle,
    Working,
    Blocked(BlockedKind),
    Done,
    Error,
}

#[must_use]
pub fn status_for_app(app: &App, phase: ShellPhase) -> RexStatus {
    match app.view_stack.top_kind() {
        Some(ModalKind::UserInput) => return RexStatus::Blocked(BlockedKind::Question),
        Some(ModalKind::Approval | ModalKind::Elevation) => {
            return RexStatus::Blocked(BlockedKind::Permission);
        }
        _ => {}
    }
    match phase {
        ShellPhase::Approval => RexStatus::Blocked(BlockedKind::Permission),
        ShellPhase::Waiting => {
            if app.pending_user_input_prompt.is_some() {
                RexStatus::Blocked(BlockedKind::Question)
            } else if !app.pending_child_requests.is_empty() {
                RexStatus::Blocked(BlockedKind::Permission)
            } else {
                RexStatus::Blocked(BlockedKind::Question)
            }
        }
        ShellPhase::Working | ShellPhase::Verifying => RexStatus::Working,
        ShellPhase::Done => RexStatus::Done,
        ShellPhase::Failed => RexStatus::Error,
        ShellPhase::Idle | ShellPhase::Typing => RexStatus::Idle,
    }
}

#[derive(Clone, PartialEq, Eq)]
struct ResumeToken(String);

impl fmt::Debug for ResumeToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ResumeToken([REDACTED])")
    }
}

impl ResumeToken {
    fn parse(raw: String) -> Option<Self> {
        let valid = !raw.is_empty()
            && raw
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
        valid.then_some(Self(raw))
    }

    fn as_bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RexEnv {
    resume_token: Option<ResumeToken>,
}

impl RexEnv {
    fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Option<Self> {
        let non_empty = |key: &str| get(key).filter(|value| !value.trim().is_empty());
        non_empty("REX_BLOCK")?;
        let resume_token = non_empty("OSC7577_TOKEN").and_then(ResumeToken::parse);
        Some(Self { resume_token })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ResumeTarget {
    session_id: String,
    cwd: Option<String>,
}

fn has_control_char(value: &str) -> bool {
    value
        .chars()
        .any(|c| matches!(c, '\u{0000}'..='\u{001F}' | '\u{007F}'..='\u{009F}'))
}

fn valid_session_id(session_id: &str) -> bool {
    !session_id.is_empty()
        && !has_control_char(session_id)
        && !session_id.chars().any(char::is_whitespace)
}

fn absolute_cwd(workspace: &Path) -> Option<String> {
    let resolved = if workspace.is_absolute() {
        workspace.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(workspace)
    };
    let text = resolved.to_str()?;
    (!text.is_empty() && !has_control_char(text)).then(|| text.to_owned())
}

fn resume_target_for_app(app: &App) -> Option<ResumeTarget> {
    if app.cloud_thread.is_some() {
        return None;
    }
    let session_id = app.current_session_id.as_deref().map(str::trim)?;
    if !valid_session_id(session_id) {
        return None;
    }
    let resumable = !app.api_messages.is_empty()
        || app.is_loading
        || crate::tui::ui::frame::count_user_history_cells(app) > 0
        || app.goal.objective.is_some()
        || app.window_title.is_some();
    if !resumable {
        return None;
    }
    Some(ResumeTarget {
        session_id: session_id.to_owned(),
        cwd: absolute_cwd(&app.workspace),
    })
}

#[must_use]
pub fn encode_status_osc7501(status: RexStatus) -> String {
    match status {
        RexStatus::Idle => format!("\x1b]7501;state=idle:app={APP_ID}\x1b\\"),
        RexStatus::Working => format!("\x1b]7501;state=working:app={APP_ID}\x1b\\"),
        RexStatus::Blocked(kind) => {
            format!(
                "\x1b]7501;state=blocked:kind={}:app={APP_ID}\x1b\\",
                kind.as_str()
            )
        }
        RexStatus::Done => format!("\x1b]7501;state=done:app={APP_ID}\x1b\\"),
        RexStatus::Error => format!("\x1b]7501;state=error:app={APP_ID}\x1b\\"),
    }
}

#[must_use]
pub fn encode_clear_status_osc7501() -> &'static str {
    "\x1b]7501;state=clear\x1b\\"
}

fn compute_osc7577_mac(body: &str, token: &ResumeToken) -> String {
    let mut hasher = Sha256::new();
    hasher.update(body.as_bytes());
    hasher.update(b":");
    hasher.update(token.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn format_osc7577(body: &str, token: &ResumeToken) -> String {
    let mac = compute_osc7577_mac(body, token);
    format!("\x1b]7577;{body}:mac={mac}\x1b\\")
}

fn encode_resume_argv_osc7577(
    pid: u32,
    time: u64,
    argv: &[&str],
    cwd: Option<&str>,
    token: &ResumeToken,
) -> Option<String> {
    if pid == 0 || time == 0 || argv.is_empty() {
        return None;
    }
    if argv.iter().any(|arg| has_control_char(arg)) {
        return None;
    }
    let first = argv[0];
    if first.is_empty() || first.starts_with('-') {
        return None;
    }
    let encoded_argv: Vec<String> = argv
        .iter()
        .map(|arg| BASE64_STANDARD.encode(arg.as_bytes()))
        .collect();
    let base_body = format!("pid={pid}:time={time}:argv={}", encoded_argv.join(","));
    if let Some(dir) = cwd
        && !dir.is_empty()
        && !has_control_char(dir)
    {
        let body = format!("{base_body}:cwd={}", BASE64_STANDARD.encode(dir.as_bytes()));
        let seq = format_osc7577(&body, token);
        if seq.len() <= OSC7577_MAX_BYTES {
            return Some(seq);
        }
    }
    let seq = format_osc7577(&base_body, token);
    (seq.len() <= OSC7577_MAX_BYTES).then_some(seq)
}

fn encode_resume_clear_osc7577(pid: u32, time: u64, token: &ResumeToken) -> Option<String> {
    if pid == 0 || time == 0 {
        return None;
    }
    let body = format!("pid={pid}:time={time}:clear=1");
    Some(format_osc7577(&body, token))
}

struct RexState {
    env: RexEnv,
    pid: u32,
    last_status: Option<RexStatus>,
    last_resume: Option<ResumeTarget>,
    last_time: u64,
    released: bool,
}

impl RexState {
    fn new(env: RexEnv, pid: u32) -> Self {
        Self {
            env,
            pid,
            last_status: None,
            last_resume: None,
            last_time: 0,
            released: false,
        }
    }

    fn next_time(&mut self, now: u64) -> u64 {
        let next = now.max(self.last_time).max(1);
        self.last_time = next;
        next
    }

    fn sync_at<W: Write>(
        &mut self,
        writer: &mut W,
        status: RexStatus,
        resume: Option<ResumeTarget>,
        now: u64,
    ) {
        if self.released {
            return;
        }
        let mut out = String::new();
        if self.last_status != Some(status) {
            out.push_str(&encode_status_osc7501(status));
            self.last_status = Some(status);
        }
        if let Some(token) = self.env.resume_token.clone()
            && self.last_resume != resume
        {
            let time = self.next_time(now);
            match &resume {
                Some(target) => {
                    let argv = [APP_ID, "--resume", target.session_id.as_str()];
                    if let Some(seq) = encode_resume_argv_osc7577(
                        self.pid,
                        time,
                        &argv,
                        target.cwd.as_deref(),
                        &token,
                    ) {
                        out.push_str(&seq);
                        self.last_resume = resume;
                    } else if self.last_resume.is_some()
                        && let Some(clear) = encode_resume_clear_osc7577(self.pid, time, &token)
                    {
                        out.push_str(&clear);
                        self.last_resume = None;
                    }
                }
                None => {
                    if let Some(clear) = encode_resume_clear_osc7577(self.pid, time, &token) {
                        out.push_str(&clear);
                    }
                    self.last_resume = None;
                }
            }
        }
        if !out.is_empty() {
            let _ = writer.write_all(out.as_bytes());
            let _ = writer.flush();
        }
    }

    fn release_at<W: Write>(&mut self, writer: &mut W, now: u64) {
        if self.released {
            return;
        }
        self.released = true;
        let mut out = String::from(encode_clear_status_osc7501());
        if self.last_resume.take().is_some()
            && let Some(token) = self.env.resume_token.clone()
        {
            let time = self.next_time(now);
            if let Some(clear) = encode_resume_clear_osc7577(self.pid, time, &token) {
                out.push_str(&clear);
            }
        }
        self.last_status = None;
        let _ = writer.write_all(out.as_bytes());
        let _ = writer.flush();
    }
}

static STATE: OnceLock<Option<Mutex<RexState>>> = OnceLock::new();

fn state() -> Option<&'static Mutex<RexState>> {
    STATE
        .get_or_init(|| {
            let env = RexEnv::from_lookup(|key| std::env::var(key).ok())?;
            Some(Mutex::new(RexState::new(env, std::process::id())))
        })
        .as_ref()
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(1, |d| d.as_secs().max(1))
}

pub fn sync<W: Write>(writer: &mut W, app: &App, phase: ShellPhase) {
    let Some(lock) = state() else {
        return;
    };
    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let status = status_for_app(app, phase);
    let resume = resume_target_for_app(app);
    guard.sync_at(writer, status, resume, unix_now());
}

pub fn release<W: Write>(writer: &mut W) {
    let Some(lock) = state() else {
        return;
    };
    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    guard.release_at(writer, unix_now());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::test_support::{test_app_with_options, test_tui_options};
    use crate::tui::user_input::UserInputView;
    use codewhale_engine::tools::user_input::{UserInputQuestion, UserInputRequest};
    use codewhale_models::{ContentBlock, Message, Role};
    use std::path::PathBuf;

    #[test]
    fn outside_rex_env_lookup_is_inactive() {
        assert_eq!(RexEnv::from_lookup(|_| None), None);
        assert_eq!(
            RexEnv::from_lookup(|k| (k == "OSC7577_TOKEN").then(|| "a".repeat(32))),
            None
        );
        assert_eq!(
            RexEnv::from_lookup(|k| (k == "REX_BLOCK").then(|| "   ".to_string())),
            None
        );
    }

    #[test]
    fn resume_token_debug_is_redacted() {
        let secret = "super-secret-rex-token-0123456789";
        let env = RexEnv::from_lookup(|k| match k {
            "REX_BLOCK" => Some("blk_1".into()),
            "OSC7577_TOKEN" => Some(secret.into()),
            _ => None,
        })
        .expect("rex env");
        let debug = format!("{env:?}");
        assert!(!debug.contains(secret), "{debug}");
        assert!(debug.contains("REDACTED"), "{debug}");
    }

    #[test]
    fn osc7577_matches_spec_test_vectors() {
        let token = ResumeToken::parse("dummy-token-replace-me".into()).unwrap();
        let report = encode_resume_argv_osc7577(
            74877,
            1_795_543_200,
            &[
                "nvim",
                "-S",
                "/home/user/.local/state/nvim/sessions/8f2c1d.vim",
            ],
            None,
            &token,
        )
        .unwrap();
        assert_eq!(
            report,
            "\x1b]7577;pid=74877:time=1795543200:argv=bnZpbQ==,LVM=,L2hvbWUvdXNlci8ubG9jYWwvc3RhdGUvbnZpbS9zZXNzaW9ucy84ZjJjMWQudmlt:mac=9dbb99bfb856749a87563839d7ce9062818d78cf25909db93f309e0cd3b1909b\x1b\\"
        );

        let clear = encode_resume_clear_osc7577(74877, 1_795_543_200, &token).unwrap();
        assert_eq!(
            clear,
            "\x1b]7577;pid=74877:time=1795543200:clear=1:mac=c30603369f98fef581a4098be889175b0c74f0641e49f8b25f4326cb38f97c93\x1b\\"
        );

        let with_cwd = encode_resume_argv_osc7577(
            74877,
            1_795_543_200,
            &["lazygit"],
            Some("/home/user/src/project"),
            &token,
        )
        .unwrap();
        assert_eq!(
            with_cwd,
            "\x1b]7577;pid=74877:time=1795543200:argv=bGF6eWdpdA==:cwd=L2hvbWUvdXNlci9zcmMvcHJvamVjdA==:mac=35cb909805c380336efd3689a125acc774a9dec8422a1d21492ebec06ca758e1\x1b\\"
        );
    }

    #[test]
    fn osc7501_emits_all_states_deduplicates_and_clears_on_release() {
        let token = ResumeToken::parse("dummy-token-replace-me".into()).unwrap();
        let mut state = RexState::new(
            RexEnv {
                resume_token: Some(token),
            },
            4242,
        );
        let mut buf = Vec::new();
        let target = ResumeTarget {
            session_id: "015d3962-6f9e-45c3-92bc-c7cef5068215".into(),
            cwd: Some("/tmp/ws".into()),
        };

        state.sync_at(&mut buf, RexStatus::Idle, None, 1_795_543_200);
        assert_eq!(
            String::from_utf8(buf.clone()).unwrap(),
            "\x1b]7501;state=idle:app=codewhale\x1b\\"
        );

        buf.clear();
        state.sync_at(&mut buf, RexStatus::Idle, None, 1_795_543_201);
        assert!(buf.is_empty());

        for (status, expected) in [
            (
                RexStatus::Working,
                "\x1b]7501;state=working:app=codewhale\x1b\\",
            ),
            (
                RexStatus::Blocked(BlockedKind::Permission),
                "\x1b]7501;state=blocked:kind=permission:app=codewhale\x1b\\",
            ),
            (
                RexStatus::Blocked(BlockedKind::Question),
                "\x1b]7501;state=blocked:kind=question:app=codewhale\x1b\\",
            ),
            (RexStatus::Done, "\x1b]7501;state=done:app=codewhale\x1b\\"),
            (
                RexStatus::Error,
                "\x1b]7501;state=error:app=codewhale\x1b\\",
            ),
        ] {
            buf.clear();
            state.sync_at(&mut buf, status, Some(target.clone()), 1_795_543_202);
            let emitted = String::from_utf8(buf.clone()).unwrap();
            assert!(emitted.starts_with(expected), "{emitted}");
            if status == RexStatus::Working {
                assert!(emitted.contains("\x1b]7577;pid=4242:time=1795543202:argv="));
                assert!(!emitted.contains("dummy-token-replace-me"));
            } else {
                assert!(!emitted.contains("\x1b]7577;"), "unchanged resume re-sent");
            }
        }

        buf.clear();
        state.release_at(&mut buf, 1_795_543_203);
        let cleared = String::from_utf8(buf).unwrap();
        assert!(cleared.starts_with("\x1b]7501;state=clear\x1b\\"));
        assert!(cleared.contains("\x1b]7577;pid=4242:time=1795543203:clear=1:mac="));
        assert!(!cleared.contains("dummy-token-replace-me"));
    }

    #[test]
    fn status_for_app_distinguishes_question_modal_from_permission() {
        let mut app = test_app_with_options(test_tui_options(PathBuf::from(".")));
        app.current_session_id = Some("015d3962-6f9e-45c3-92bc-c7cef5068215".into());
        assert_eq!(status_for_app(&app, ShellPhase::Idle), RexStatus::Idle);
        assert_eq!(resume_target_for_app(&app), None);

        app.push_api_message(Message {
            role: Role::User,
            content: vec![ContentBlock::Text {
                text: "hello".into(),
                cache_control: None,
            }],
        });
        assert_eq!(
            resume_target_for_app(&app).map(|t| t.session_id),
            Some("015d3962-6f9e-45c3-92bc-c7cef5068215".into())
        );

        let request = UserInputRequest {
            require_typed_answers: false,
            questions: vec![UserInputQuestion {
                id: "q1".into(),
                header: "Choice".into(),
                question: "Pick one?".into(),
                detail: None,
                intent: None,
                options: Vec::new(),
                allow_free_text: false,
                multi_select: false,
            }],
        };
        app.view_stack
            .push(UserInputView::new("req-1", request, app.ui_locale));
        assert_eq!(
            status_for_app(&app, ShellPhase::from_app(&app)),
            RexStatus::Blocked(BlockedKind::Question)
        );
    }
}
