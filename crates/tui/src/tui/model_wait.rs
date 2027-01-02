use std::time::{Duration, Instant};

use codewhale_engine::core::engine::turn_heartbeat::TurnPhase;

use crate::tui::app::App;

pub(crate) const SHOW_AFTER: Duration = Duration::from_secs(3);
pub(crate) const OFFER_AFTER: Duration = Duration::from_secs(10);

#[derive(Debug, Default)]
pub struct ModelWait {
    since: Option<Instant>,
    polls: std::collections::BTreeMap<String, ShellPoll>,
    answered_turn: Option<Instant>,
    painted: (Option<(bool, u64)>, Option<u64>),
}

#[derive(Debug)]
struct ShellPoll {
    turn: Instant,
    since: Option<Instant>,
    limit: Option<Duration>,
    target: Option<&'static str>,
}

pub(super) fn shell_target(command: &str) -> Option<&'static str> {
    let commands = command.split([';', '&', '|', '\n']).map(str::trim_start);
    let mut labels = commands.filter_map(|command| {
        let mut parts = command.split_whitespace().skip_while(|part| {
            matches!(
                *part,
                "env"
                    | "scripts/with-hermetic-test-home.sh"
                    | "./scripts/with-hermetic-test-home.sh"
            ) || part.split_once('=').is_some_and(|(key, _)| {
                !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            })
        });
        let program = match parts.next()? {
            "scripts/dev-cargo.sh" | "./scripts/dev-cargo.sh" => "cargo",
            program => program,
        };
        match (program, parts.next(), parts.next()) {
            ("gh", Some("run"), Some("watch")) => Some("gh run watch"),
            ("cargo", Some("check"), _) => Some("cargo check"),
            ("cargo", Some("test"), _) => Some("cargo test"),
            ("cargo", Some("nextest"), _) => Some("cargo nextest"),
            ("cargo", Some("fmt"), _) => Some("cargo fmt"),
            ("cargo", Some("build"), _) => Some("cargo build"),
            ("npm", Some("test"), _) => Some("npm test"),
            ("git", Some("fetch"), _) => Some("git fetch"),
            _ => None,
        }
    });
    let first = labels.next()?;
    match (first, labels.next()) {
        ("cargo fmt", Some("cargo check")) => Some("cargo fmt + check"),
        (_, None) => Some(first),
        _ => None,
    }
}

impl ModelWait {
    pub(crate) fn queue_shell_poll(
        &mut self,
        id: &str,
        turn: Option<Instant>,
        input: &serde_json::Value,
        target: Option<&'static str>,
    ) {
        let Some(turn) = turn else { return };
        self.polls.retain(|_, p| p.turn == turn);
        if input
            .get("wait")
            .or_else(|| input.get("block"))
            .and_then(serde_json::Value::as_bool)
            != Some(true)
            || codewhale_engine::tools::tasks::task_shell_wait_requests_cancel(input)
        {
            return;
        }
        let limit = input
            .get("timeout_ms")
            .and_then(serde_json::Value::as_u64)
            .map(Duration::from_millis);
        self.polls.insert(
            id.to_owned(),
            ShellPoll {
                turn,
                since: None,
                limit,
                target,
            },
        );
    }

    pub(crate) fn begin_shell_poll(&mut self, id: &str) -> bool {
        if let Some(poll) = self.polls.get_mut(id) {
            poll.since.get_or_insert_with(Instant::now);
            return true;
        }
        false
    }

    pub(crate) fn clear_shell_polls(&mut self) {
        self.polls.clear();
    }

    pub(crate) fn finish_shell_poll(&mut self, id: &str) {
        self.polls.remove(id);
    }
}

fn running_poll(app: &App) -> Option<(Instant, &ShellPoll)> {
    let turn = app.turn_started_at?;
    app.model_wait
        .polls
        .values()
        .filter(|p| p.turn == turn)
        .filter_map(|p| Some((p.since?, p)))
        .min_by_key(|(since, _)| *since)
}

pub(crate) fn repaint_due(app: &mut App, now: Instant) -> bool {
    let seconds = |since: Instant| now.saturating_duration_since(since).as_secs();
    let wait = match running_poll(app) {
        Some((since, _)) => Some((true, seconds(since))),
        None if app.is_loading && app.external_agent.is_none() => app
            .model_wait
            .since
            .map(|since| now.saturating_duration_since(since))
            .filter(|waited| *waited >= SHOW_AFTER)
            .map(|waited| (false, waited.as_secs())),
        None => None,
    };
    let shown = (wait, app.turn_started_at.map(seconds));
    std::mem::replace(&mut app.model_wait.painted, shown) != shown
}

pub(crate) fn shell_clock(app: &App, available: usize) -> Option<String> {
    use codewhale_command_contract::elapsed::format_elapsed_secs;
    use codewhale_localization::MessageId;
    use unicode_width::UnicodeWidthStr;
    let (since, poll) = running_poll(app)?;
    let elapsed = since.elapsed();
    let time = format_elapsed_secs(elapsed.as_secs());
    let limit = poll
        .limit
        .map(|d| format!(" / {}", format_elapsed_secs(d.as_secs())))
        .unwrap_or_default();
    let waiting = app.tr(MessageId::WorkflowStatusWaiting);
    let shell = app.tr(MessageId::ApprovalCategoryShell);
    let target = poll.target.unwrap_or(shell.as_ref());
    let full = format!("{waiting} · {target} {time}{limit}");
    [
        format!("{full} · /jobs"),
        full,
        format!("{waiting} · {target} {time}"),
        format!("{waiting} {time}{limit}"),
        format!("{waiting} {time}"),
    ]
    .into_iter()
    .find(|s| s.width() <= available)
}

pub(crate) fn note(app: &mut App, phase: TurnPhase, answered: bool, now: Instant) {
    if !app.is_loading || app.turn_started_at.is_none() {
        app.model_wait.since = None;
        return;
    }
    if answered
        || phase == TurnPhase::Tools
        || app.streaming_message_index.is_some()
        || app.streaming_thinking_active_entry.is_some()
    {
        app.model_wait.answered_turn = app.turn_started_at;
    }
    if app.model_wait.answered_turn == app.turn_started_at {
        app.model_wait.since = None;
        return;
    }
    match phase {
        TurnPhase::AwaitingModel => {
            app.model_wait.since.get_or_insert(now);
        }
        TurnPhase::Streaming => {}
        TurnPhase::Idle | TurnPhase::Preparing | TurnPhase::Compacting | TurnPhase::Tools => {
            app.model_wait.since = None;
        }
    }
}

pub(crate) fn elapsed(app: &App) -> Option<Duration> {
    if !app.is_loading || app.external_agent.is_some() {
        return None;
    }
    app.model_wait.since.map(|since| since.elapsed())
}

#[cfg(test)]
pub(crate) fn begin_for_test(app: &mut App, waited: Duration) {
    let started = Instant::now() - waited;
    app.is_loading = true;
    app.turn_started_at = Some(started);
    note(app, TurnPhase::AwaitingModel, false, started);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        crate::tui::test_support::test_app_with_options(crate::tui::test_support::test_tui_options(
            ".",
        ))
    }

    #[test]
    fn shell_wait_identifies_wrapped_nextest_without_arguments() {
        for command in [
            "CARGO_BUILD_JOBS=4 scripts/dev-cargo.sh nextest run -p private",
            "env RUSTFLAGS=-Dwarnings scripts/with-hermetic-test-home.sh cargo nextest run -p private",
        ] {
            assert_eq!(shell_target(command), Some("cargo nextest"));
        }
        assert_eq!(shell_target("echo cargo nextest run"), None);
    }

    #[test]
    fn shell_wait_clock_tracks_the_call_and_never_echoes_arguments() {
        let mut app = app();
        app.ui_locale = codewhale_localization::Locale::En;
        let turn = Instant::now() - Duration::from_secs(2232);
        app.turn_started_at = Some(turn);
        let target =
            shell_target("cd project && cargo fmt --check && cargo check -p private-name | tail");
        assert_eq!(target, Some("cargo fmt + check"));
        assert_eq!(
            shell_target("gh run watch 123 --repo private"),
            Some("gh run watch")
        );
        assert_eq!(shell_target("custom-script secret"), None);
        let input = serde_json::json!({"wait":true,"timeout_ms":300000});
        app.model_wait
            .queue_shell_poll("one", Some(turn), &input, target);
        assert!(shell_clock(&app, 100).is_none());
        assert!(app.model_wait.begin_shell_poll("one"));
        app.model_wait.polls.get_mut("one").unwrap().since =
            Some(Instant::now() - Duration::from_secs(31));
        let full = shell_clock(&app, 100).unwrap();
        assert!(full.starts_with("waiting · cargo fmt + check "), "{full}");
        assert!(full.ends_with(" / 5m 00s · /jobs"), "{full}");
        assert!(!full.contains("37m"));
        assert!(shell_clock(&app, 22).unwrap().len() <= 22);
        app.turn_started_at = Some(Instant::now());
        assert!(shell_clock(&app, 100).is_none());
        app.turn_started_at = Some(turn);
        app.model_wait.finish_shell_poll("one");
        assert!(shell_clock(&app, 100).is_none());
        for input in [
            serde_json::json!({"wait":false}),
            serde_json::json!({"wait":true,"cancel":true}),
        ] {
            app.model_wait
                .queue_shell_poll("two", Some(turn), &input, target);
            assert!(!app.model_wait.begin_shell_poll("two"));
            assert!(shell_clock(&app, 100).is_none());
        }
    }

    #[test]
    fn a_ping_is_not_an_answer_but_visible_content_is() {
        type Show = fn(&mut App);
        let shows: [(Show, TurnPhase); 3] = [
            (
                |app| app.streaming_message_index = Some(0),
                TurnPhase::Streaming,
            ),
            (
                |app| app.streaming_thinking_active_entry = Some(0),
                TurnPhase::Streaming,
            ),
            (|_| {}, TurnPhase::Tools),
        ];
        for (show, phase) in shows {
            let mut app = app();
            begin_for_test(&mut app, Duration::from_secs(5));
            note(&mut app, TurnPhase::Streaming, false, Instant::now());
            assert!(elapsed(&app).is_some_and(|waited| waited >= SHOW_AFTER));
            show(&mut app);
            note(&mut app, phase, false, Instant::now());
            assert_eq!(elapsed(&app), None);
        }
    }

    #[test]
    fn a_reply_that_opens_with_a_tool_call_ends_the_wait() {
        let mut app = app();
        begin_for_test(&mut app, Duration::from_secs(12));
        note(&mut app, TurnPhase::Streaming, false, Instant::now());
        assert!(elapsed(&app).is_some_and(|waited| waited >= OFFER_AFTER));
        note(&mut app, TurnPhase::Streaming, true, Instant::now());
        assert_eq!(elapsed(&app), None);
        note(&mut app, TurnPhase::AwaitingModel, false, Instant::now());
        assert_eq!(elapsed(&app), None);
    }

    #[test]
    fn only_the_first_reply_of_a_turn_is_waited_for() {
        let mut app = app();
        begin_for_test(&mut app, Duration::from_secs(5));
        note(&mut app, TurnPhase::Tools, false, Instant::now());
        note(&mut app, TurnPhase::AwaitingModel, false, Instant::now());
        assert_eq!(elapsed(&app), None);

        app.turn_started_at = Some(Instant::now());
        note(&mut app, TurnPhase::AwaitingModel, false, Instant::now());
        assert!(elapsed(&app).is_some());
    }

    #[test]
    fn nothing_is_waited_for_without_a_running_turn() {
        let mut app = app();
        note(&mut app, TurnPhase::AwaitingModel, false, Instant::now());
        assert_eq!(elapsed(&app), None);

        begin_for_test(&mut app, Duration::from_secs(5));
        app.is_loading = false;
        assert_eq!(elapsed(&app), None);
        note(&mut app, TurnPhase::Idle, false, Instant::now());
        app.is_loading = true;
        assert_eq!(elapsed(&app), None);
    }
}
