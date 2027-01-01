//! Golden-buffer contract for the posture bar — the first row under the
//! composer. Goldens: `footer_{w}x{h}` — the one-row band at the bottom of
//! each blocker-size buffer. Re-bless by DELETING the golden and running
//! with `CODEWHALE_BLESS_GOLDENS=1`.

use ratatui::layout::Rect;
use unicode_width::UnicodeWidthChar;

use super::{ChromeInk, TidelineFooter, render_tideline_footer};
use crate::tui::golden_harness::{BLOCKER_SIZES, assert_matches_golden, render_golden_text};
use codewhale_palette::UI_THEME;

struct Fixture {
    permission: (&'static str, ChromeInk),
    permission_key: Option<&'static str>,
    turn_clock: Option<(&'static str, ChromeInk)>,
    counts: Vec<(String, ChromeInk)>,
    session_clock: Option<(&'static str, ChromeInk)>,
    hint: Option<(&'static str, ChromeInk)>,
    context_percent: u8,
    right: Option<(&'static str, ChromeInk)>,
}

/// A working turn with two sub-agents on the Ask dial stop.
fn working() -> Fixture {
    Fixture {
        permission: ("ask", ChromeInk::PermissionAsk),
        permission_key: Some("Shift+Tab to change"),
        turn_clock: Some(("working 1m 15s", ChromeInk::Active)),
        counts: vec![("2 agents".to_string(), ChromeInk::Active)],
        session_clock: Some(("worked 41m 12s", ChromeInk::Active)),
        hint: Some(("Esc to interrupt", ChromeInk::MetadataHint)),
        context_percent: 61,
        right: None,
    }
}

impl Fixture {
    fn widget<'a>(&'a self, theme: &'a codewhale_palette::UiTheme) -> TidelineFooter<'a> {
        TidelineFooter::new(theme, self.permission)
            .permission_key(self.permission_key)
            .turn_clock(self.turn_clock)
            .counts(&self.counts)
            .session_clock(self.session_clock)
            .hint(self.hint)
            .context_percent(self.context_percent)
            .right(self.right)
    }
}

fn draw(width: u16, height: u16, footer: &TidelineFooter<'_>) -> String {
    render_golden_text(width, height, |buf| {
        // The shell reserves exactly one row for the bar.
        render_tideline_footer(
            Rect::new(0, height.saturating_sub(1), width, 1),
            buf,
            footer,
        );
    })
}

#[test]
fn footer_matches_goldens_at_blocker_sizes() {
    let fixture = working();
    for (w, h) in BLOCKER_SIZES {
        let footer = fixture.widget(&UI_THEME);
        let rows = draw(w, h, &footer);
        assert_matches_golden(
            &format!("footer_{w}x{h}"),
            &format!("{}\n", rows.trim_end()),
        );
    }
}

/// The dial chip with its key, the working clock, live counts, then the one
/// hint that applies now.
#[test]
fn posture_bar_reads_dial_clock_counts_hint() {
    let text = draw(120, 30, &working().widget(&UI_THEME));
    let band = text.lines().last().unwrap_or_default().trim_end();
    assert_eq!(
        band,
        " ● ask  Shift+Tab to change │ working 1m 15s   2 agents   worked 41m 12s   Esc to interrupt"
    );
}

/// Experience mark 8: the current permission reads without color. With every
/// ink stripped the row still marks which chip is the permission in force
/// (`●`) and says what its key does, instead of printing two look-alike
/// `word (key)` chips that read as a menu of options.
#[test]
fn current_permission_is_identifiable_without_color() {
    for (w, h) in BLOCKER_SIZES {
        let text = draw(w, h, &working().widget(&UI_THEME));
        let band = text.lines().last().unwrap_or_default();
        assert!(band.starts_with(" ● ask"), "{w}x{h}: {band}");
        assert_eq!(band.matches('●').count(), 1, "{w}x{h}: {band}");
        assert!(band.contains("Shift+Tab to change"), "{w}x{h}: {band}");
        assert!(!band.contains("(Shift+Tab)"), "{w}x{h}: {band}");
    }
}

#[test]
fn activity_stays_visible_below_the_context_warning() {
    for pct in [0u8, 12, 61, 79] {
        let mut fixture = working();
        fixture.context_percent = pct;
        let text = draw(120, 32, &fixture.widget(&UI_THEME));
        assert!(text.contains("working 1m 15s"), "{text}");
        assert!(text.contains("worked 41m 12s"), "{text}");
        assert!(text.contains("2 agents"), "{text}");
    }
}

#[test]
fn posture_bar_warns_at_eighty_percent_cap() {
    let mut fixture = working();
    fixture.context_percent = 83;
    let text = draw(100, 30, &fixture.widget(&UI_THEME));
    assert!(text.contains("▲ surface soon — /compact"), "{text}");
    assert!(!text.contains("Esc to interrupt"), "{text}");
}

/// The cap warning outranks the clock: a working session that cannot start
/// its next turn needs the instruction more than it needs the stopwatch.
#[test]
fn cap_warning_outranks_the_clock_when_only_one_fits() {
    let mut fixture = working();
    fixture.context_percent = 83;
    let mut saw_warning_alone = false;
    for width in 8..=160u16 {
        let text = draw(width, 12, &fixture.widget(&UI_THEME));
        let warning = text.contains("surface soon");
        let clock = text.contains("worked 41m 12s");
        assert!(
            !(clock && !warning),
            "width {width} kept the clock and shed the cap warning: {text}"
        );
        if warning && !clock {
            saw_warning_alone = true;
        }
    }
    assert!(saw_warning_alone, "no width shed the clock alone");
}

/// The right slot is the notice when one is owed, else the remote-control
/// state; it never covers the permission chip.
#[test]
fn posture_bar_pins_notice_or_remote_control_right() {
    let mut fixture = working();
    fixture.right = Some(("/rc connected", ChromeInk::Info));
    let text = draw(100, 30, &fixture.widget(&UI_THEME));
    assert!(text.trim_end().ends_with("/rc connected"), "{text}");
    assert!(text.contains(" ● ask  Shift+Tab to change"), "{text}");

    fixture.right = Some(("Auto-denied exec_shell", ChromeInk::Attention));
    let text = draw(100, 30, &fixture.widget(&UI_THEME));
    assert!(
        text.trim_end().ends_with("Auto-denied exec_shell"),
        "{text}"
    );

    // Narrow: the notice truncates against the permission floor, never
    // over it.
    let narrow = draw(30, 12, &fixture.widget(&UI_THEME));
    assert!(narrow.contains(" ask"), "{narrow}");
}

/// Shed ladder, most expendable first: the session clock, the permission
/// key (a binding reminder, and the widest optional item), the hint, the
/// counts, the turn clock. The permission chip never sheds (#5796), and the
/// turn clock is the last live fact to go: a row that drops it for a static
/// hint leaves a working session looking dead (CW-8264).
#[test]
fn posture_bar_sheds_static_hints_before_the_turn_clock() {
    let fixture = working();
    let narrowest_showing = |needle: &str| -> u16 {
        (8..=160u16)
            .filter(|w| draw(*w, 3, &fixture.widget(&UI_THEME)).contains(needle))
            .min()
            .unwrap_or_else(|| panic!("{needle} never painted"))
    };
    let turn_clock = narrowest_showing("working 1m 15s");
    let session_clock = narrowest_showing("worked 41m 12s");
    let hint = narrowest_showing("Esc to interrupt");
    let counts = narrowest_showing("2 agents");
    let permission_key = narrowest_showing("Shift+Tab to change");
    assert!(
        session_clock > permission_key
            && permission_key > hint
            && hint > counts
            && counts > turn_clock,
        "turn_clock@{turn_clock} session_clock@{session_clock} hint@{hint} counts@{counts} permission_key@{permission_key}"
    );
    for w in 8..=160u16 {
        let text = draw(w, 3, &fixture.widget(&UI_THEME));
        assert!(
            text.contains("ask"),
            "{w}: the permission chip never sheds: {text}"
        );
    }
}

/// `tui.posture_bar = "compact"` (#5950) starts the ladder past the clocks,
/// the hint and the counts at any width: the row states its posture — the
/// dial chip, and the cap warning when it is owed — and
/// nothing live. Width still sheds from there, and the right slot is
/// untouched.
#[test]
fn compact_posture_bar_states_posture_and_nothing_live() {
    let mut fixture = working();
    fixture.right = Some(("/rc connected", ChromeInk::Info));
    let wide = draw(160, 3, &fixture.widget(&UI_THEME).compact(true));
    for kept in [" ● ask", "/rc connected"] {
        assert!(wide.contains(kept), "compact keeps {kept}: {wide}");
    }
    for gone in [
        "working 1m 15s",
        "worked 41m 12s",
        "Shift+Tab to change",
        "2 agents",
        "Esc to interrupt",
    ] {
        assert!(!wide.contains(gone), "compact drops {gone}: {wide}");
    }
    // The full row at the same width is the row the user had before.
    assert!(draw(160, 3, &fixture.widget(&UI_THEME)).contains("working 1m 15s"));

    // The cap warning is not a hint: a compact row still says what to do
    // about a full context.
    fixture.context_percent = 85;
    let capped = draw(160, 3, &fixture.widget(&UI_THEME).compact(true));
    assert!(capped.contains("surface soon"), "{capped}");
    assert!(!capped.contains("Esc to interrupt"), "{capped}");

    for w in 8..=160u16 {
        let text = draw(w, 3, &fixture.widget(&UI_THEME).compact(true));
        assert!(
            text.contains("ask"),
            "{w}: the permission chip never sheds: {text}"
        );
        assert!(
            !text.contains("working") && !text.contains("agents"),
            "{w}: nothing live in a compact row: {text}"
        );
    }
}

/// The dial key prints only when the caller says the binding is live.
#[test]
fn posture_bar_prints_cycle_keys_only_when_live() {
    let mut fixture = working();
    fixture.permission_key = None;
    let text = draw(120, 30, &fixture.widget(&UI_THEME));
    assert!(
        text.contains(" ● ask │ working 1m 15s   2 agents   worked 41m 12s"),
        "{text}"
    );
    assert!(!text.contains('('), "{text}");
}

#[test]
fn posture_bar_ascii_safe_projects_glyphs() {
    let mut fixture = working();
    fixture.context_percent = 90;
    let text = draw(100, 30, &fixture.widget(&UI_THEME).ascii_safe(true));
    let band = text.lines().last().unwrap_or_default();
    assert!(band.starts_with(" . ask"), "inset preserved: {band}");
    assert!(text.contains("^ surface soon"), "{text}");
    for ch in text.chars() {
        if ch != '\n' {
            assert_eq!(ch.width(), Some(1), "ascii-safe single-width: {ch:?}");
        }
    }
}

#[test]
fn posture_bar_degenerate_sizes_do_not_panic() {
    for (w, h) in [(0u16, 0), (2, 1), (8, 1), (300, 2)] {
        let fixture = working();
        let _ = draw(w, h, &fixture.widget(&UI_THEME));
    }
}

// ---------------------------------------------------------------------------
// Footer-hint retirement: each hint shows at 0 and 1 uses. At 2 the permission
// chord goes bare and the others are gone.
// These drive `tideline_footer_from_app` with a live session `App`, so the
// gating between the use counts and the facts is covered, not just the
// predicate in `footer_hints`.
// ---------------------------------------------------------------------------

use super::tideline_footer_from_app;
use crate::tui::app::{App, OnboardingState};
use crate::tui::footer_hints::{AGENT_ARROWS, ESC_INTERRUPT, PERMISSION_CYCLE};

fn session_app() -> App {
    let mut app = crate::tui::test_support::test_app_with_options(
        crate::tui::test_support::test_tui_options(std::path::PathBuf::from(".")),
    );
    app.onboarding = OnboardingState::None;
    app.launch.visible = false;
    app.sandbox_backend = None;
    app
}

fn set_uses(app: &mut App, key: &str, uses: u8) {
    if uses == 0 {
        app.footer_hint_uses.remove(key);
    } else {
        app.footer_hint_uses.insert(key.to_string(), uses);
    }
}

/// The dial chord explains itself while its binding is fresh, then shrinks
/// to the bare chord instead of retiring once it has been used twice. The Plan
/// stop is the chip itself: there is no separate mode chip or Tab hint.
#[test]
fn cycle_keys_explain_at_zero_and_one_use_and_go_bare_at_two() {
    let mut app = session_app();
    app.approval_mode = codewhale_execpolicy::ApprovalMode::Suggest;
    let facts = tideline_footer_from_app(&mut app, 120);
    assert_eq!(facts.permission_key.as_deref(), Some("Shift+Tab to change"));

    set_uses(&mut app, PERMISSION_CYCLE, 1);
    let facts = tideline_footer_from_app(&mut app, 120);
    assert_eq!(facts.permission_key.as_deref(), Some("Shift+Tab to change"));

    set_uses(&mut app, PERMISSION_CYCLE, 2);
    let facts = tideline_footer_from_app(&mut app, 120);
    assert_eq!(facts.permission_key.as_deref(), Some("Shift+Tab"));
    assert!(
        !facts.permission_chip.0.is_empty(),
        "the permission chip never retires with its key"
    );

    app.mode = codewhale_config::AppMode::Plan;
    let facts = tideline_footer_from_app(&mut app, 120);
    assert_eq!(
        facts.permission_chip.0,
        "Plan · files: read-only (unenforced)"
    );
}

#[test]
fn working_composer_keeps_whole_interrupt_hints_beside_the_draft() {
    use codewhale_localization::Locale;
    let mut app = session_app();
    app.ui_locale = Locale::En;
    app.posture_bar = codewhale_runtime::config::ChromeRowPreset::Full;
    app.is_loading = true;
    app.turn_started_at = Some(Instant::now());
    app.viewport.last_composer_area = Some(Rect::new(0, 16, 80, 8));
    crate::tui::shore::tick(&mut app, ratatui::layout::Size::new(80, 24), false);
    assert!(app.shore.says_work());
    for (width, expected) in [(9, "Esc"), (14, "Esc stop"), (19, "Esc to interrupt")] {
        let mut facts = tideline_footer_from_app(&mut app, width);
        facts.settle_in_foot(&app);
        let text = draw(width, 1, &facts.widget(&app.ui_theme, false));
        assert_eq!(text.trim(), expected);
    }
    crate::tui::model_wait::begin_for_test(&mut app, Duration::from_secs(12));
    let mut facts = tideline_footer_from_app(&mut app, 14);
    facts.settle_in_foot(&app);
    assert_eq!(
        draw(14, 1, &facts.widget(&app.ui_theme, false)).trim(),
        "Esc, /model"
    );
}

#[test]
fn interrupt_hints_respect_localized_cell_widths() {
    use codewhale_localization::{Locale, MessageId};
    use unicode_width::UnicodeWidthStr;
    let mut app = session_app();
    for &locale in Locale::shipped() {
        app.ui_locale = locale;
        for action in [
            MessageId::FooterHintEscInterrupt,
            MessageId::FooterHintSwitchModel,
        ] {
            let full = app.tr(action);
            for width in 9..=48 {
                let hint = super::interrupt_hint(&app, action, Some(width));
                let room = usize::from(width - 3);
                assert!(hint.width() <= room, "{locale:?} {room} {hint}");
                if full.width() <= room {
                    assert_eq!(hint, full);
                }
            }
        }
    }
}

/// A running turn advertises the interrupt affordance until Esc has been
/// used to interrupt twice.
#[test]
fn interrupt_hint_shows_at_zero_and_one_use_and_clears_at_two() {
    let mut app = session_app();
    app.is_loading = true;
    let facts = tideline_footer_from_app(&mut app, 120);
    let (text, _) = facts.hint.as_ref().expect("a running turn names Esc");
    assert!(text.contains("Esc"), "{text}");

    set_uses(&mut app, ESC_INTERRUPT, 1);
    assert!(tideline_footer_from_app(&mut app, 120).hint.is_some());

    set_uses(&mut app, ESC_INTERRUPT, 2);
    assert!(tideline_footer_from_app(&mut app, 120).hint.is_none());
}

/// #6502: while the workbar, vim Insert or agent focus owns Esc, Esc does
/// not interrupt, so the posture bar must not promise an interrupt.
#[test]
fn interrupt_hint_stands_down_while_the_workbar_owns_esc() {
    let mut app = session_app();
    app.is_loading = true;
    let names_esc = |app: &mut App| {
        tideline_footer_from_app(app, 120)
            .hint
            .is_some_and(|(text, _)| text.contains("Esc"))
    };
    assert!(names_esc(&mut app));
    app.work_surface.focused = true;
    assert!(!names_esc(&mut app));
    app.work_surface.focused = false;
    app.composer.vim_enabled = true;
    app.composer.vim_mode = crate::tui::app::VimMode::Insert;
    assert!(!names_esc(&mut app));
    app.composer.vim_mode = crate::tui::app::VimMode::Normal;
    app.agent_focus = Some(crate::tui::agent_focus::AgentFocus::new(
        "worker-1".to_string(),
        "worker-1".to_string(),
    ));
    assert!(!names_esc(&mut app));
}

#[test]
fn busy_footer_teaches_one_available_action_at_a_time() {
    let mut app = session_app();
    app.is_loading = true;
    app.subagent_cache.push(completed_subagent("agent-a"));
    let arrows = crate::tui::agent_focus::footer_agent_hints(&app);
    let first = tideline_footer_from_app(&mut app, 160).hint.unwrap().0;
    assert!(first.contains("Esc") && !first.contains(&arrows), "{first}");
    set_uses(&mut app, ESC_INTERRUPT, 2);
    assert_eq!(
        tideline_footer_from_app(&mut app, 160).hint.unwrap().0,
        arrows
    );
    app.input = "draft".into();
    assert!(tideline_footer_from_app(&mut app, 160).hint.is_none());
}

fn completed_subagent(id: &str) -> codewhale_engine::tools::subagent::SubAgentResult {
    codewhale_engine::tools::subagent::SubAgentResult {
        usage: None,
        name: id.to_string(),
        agent_id: id.to_string(),
        context_mode: "fresh".to_string(),
        fork_context: false,
        workspace: None,
        git_branch: None,
        agent_type: codewhale_agent_contract::role::FleetRole::Worker,
        assignment: codewhale_engine::tools::subagent::SubAgentAssignment {
            native_preset: None,
            objective: format!("objective-{id}"),
            role: Some("worker".to_string()),
        },
        model: String::new(),
        nickname: None,
        status: codewhale_engine::tools::subagent::SubAgentStatus::Completed,
        worker_status: None,
        runtime_permissions: None,
        parent_run_id: None,
        spawn_depth: 0,
        child_route: None,
        result: None,
        steps_taken: 0,
        checkpoint: None,
        needs_input: None,
        duration_ms: 0,
        started_at: None,
        from_prior_session: false,
        idle_ms: None,
        heartbeat_timeout_ms: None,
    }
}

/// The empty composer lends its arrows to the roster until those shortcuts
/// have been used twice. The roster entry is a finished agent: live progress
/// would put the phase back to Working, where the interrupt hint outranks.
#[test]
fn agent_arrow_hints_show_at_zero_and_one_use_and_clear_at_two() {
    let mut app = session_app();
    app.subagent_cache.push(completed_subagent("agent-a"));
    assert!(
        tideline_footer_from_app(&mut app, 120).hint.is_some(),
        "the empty composer lends its arrows to the roster"
    );

    set_uses(&mut app, AGENT_ARROWS, 1);
    assert!(tideline_footer_from_app(&mut app, 120).hint.is_some());

    set_uses(&mut app, AGENT_ARROWS, 2);
    assert!(tideline_footer_from_app(&mut app, 120).hint.is_none());
}

/// Esc Esc rewinds the conversation and leaves the files as they are. The
/// notice gets half the row and loses whole trailing sentences that do not
/// fit, so the file fact comes first: it is still on screen at 80 columns,
/// and the pointer to `/undo` joins it once the row is wide enough. The
/// notice used to read `Rewound to previous user message` and said nothing
/// about files.
#[test]
fn rewind_notice_states_the_file_fact_first_and_names_restore_when_it_fits() {
    use crate::tui::history::HistoryCell;
    let mut app = session_app();
    app.add_message(HistoryCell::User {
        content: "make whole hours read 2h".to_string(),
    });
    app.add_message(HistoryCell::Assistant {
        content: "Updated duration.mjs".to_string(),
        streaming: false,
    });

    crate::tui::ui::apply_backtrack(&mut app, 0);

    assert_eq!(app.input, "make whole hours read 2h");
    let shown = |app: &mut App, width: u16| {
        tideline_footer_from_app(app, width)
            .right
            .map(|(text, _)| text)
    };
    assert_eq!(shown(&mut app, 80).as_deref(), Some("Files not changed."));
    assert_eq!(
        shown(&mut app, 96).as_deref(),
        Some("Files not changed. Use /restore.")
    );
    assert_eq!(
        shown(&mut app, 124).as_deref(),
        Some("Files not changed. Use /restore. Conversation rewound.")
    );
}

// ---------------------------------------------------------------------------
// The working clock (#5914). The founder watching a multi-hour operate
// session could not find how long the thing had been working: the classic
// footer's `worked` chip went with the legacy footer path (146ab7f756) and
// the phase band's `working_detail` went with the 0.9.12 merged shell
// (329960fcbf). These pin what came back — both readings, the state word
// that says what the clock is counting, and its place in the shed ladder.
// ---------------------------------------------------------------------------

use std::time::{Duration, Instant};

use super::{ShellPhase, working_clock};

/// A live turn states both readings: what the session is doing now and for
/// how long, then how long it has worked in total.
#[test]
fn live_turn_clock_states_the_turn_and_the_session() {
    let mut app = session_app();
    app.ui_locale = codewhale_localization::Locale::En;
    app.is_loading = true;
    app.turn_started_at = Some(Instant::now() - Duration::from_secs(75));
    app.cumulative_turn_duration = Duration::from_secs(2_400);

    let facts = tideline_footer_from_app(&mut app, 160);
    let (turn, turn_ink) = facts.turn_clock.expect("a live turn states its elapsed");
    assert_eq!(turn, "working 1m 15s");
    assert_eq!(turn_ink, ChromeInk::Active);
    let (session, session_ink) = facts
        .session_clock
        .expect("a working session states its total");
    assert_eq!(session, "worked 41m 15s");
    assert_eq!(session_ink, ChromeInk::Active);
}

/// The session reading is model work, not wall clock: it is the sum of
/// finished turns plus the live one, so it never jumps at `TurnComplete`.
#[test]
fn session_reading_carries_finished_turns_plus_the_live_one() {
    let mut app = session_app();
    app.ui_locale = codewhale_localization::Locale::En;
    app.cumulative_turn_duration = Duration::from_secs(3_600);

    // Turn in flight: the finished total plus this turn.
    app.is_loading = true;
    app.turn_started_at = Some(Instant::now() - Duration::from_secs(30));
    let (_, live) = working_clock(&app, ShellPhase::Working, "working");
    assert_eq!(live.expect("live session clock").0, "worked 60m 30s");

    // Turn done: the engine folded it into the cumulative total, so the
    // reading is unchanged and the clock stops.
    app.is_loading = false;
    app.turn_started_at = None;
    app.cumulative_turn_duration = Duration::from_secs(3_630);
    let facts = tideline_footer_from_app(&mut app, 160);
    assert!(facts.turn_clock.is_none(), "no turn, no turn clock");
    let (idle, ink) = facts
        .session_clock
        .expect("an idle session still states its total");
    assert_eq!(idle, "worked 60m 30s");
    assert_eq!(ink, ChromeInk::MetadataValue, "a stopped clock reads quiet");
}

/// #6041: a session's first long turn must not print one duration twice.
/// The turn half names the phase; the session half returns only once a
/// finished turn makes the totals different.
#[test]
fn first_turn_does_not_repeat_the_turn_duration_as_a_session_total() {
    let mut app = session_app();
    app.ui_locale = codewhale_localization::Locale::En;
    app.is_loading = true;
    app.turn_started_at = Some(Instant::now() - Duration::from_secs(22 * 60 + 39));

    let facts = tideline_footer_from_app(&mut app, 160);
    assert_eq!(
        facts.turn_clock.expect("the turn clock states the phase").0,
        "working 22m 39s"
    );
    assert!(
        facts.session_clock.is_none(),
        "a session total that repeats the turn reading is furniture (#6041)"
    );

    // One finished turn later the two readings differ, and both are honest.
    app.cumulative_turn_duration = Duration::from_secs(14 * 60);
    let facts = tideline_footer_from_app(&mut app, 160);
    assert_eq!(
        facts
            .session_clock
            .expect("a finished total earns the chip")
            .0,
        "worked 36m 39s"
    );
}

/// Actively working, waiting on a sub-agent, and waiting on you are three
/// different readings — a bare duration cannot tell them apart.
#[test]
fn clock_distinguishes_working_from_waiting_on_something() {
    let mut app = session_app();
    app.ui_locale = codewhale_localization::Locale::En;
    app.is_loading = true;
    app.turn_started_at = Some(Instant::now() - Duration::from_secs(75));
    app.cumulative_turn_duration = Duration::from_secs(2_400);

    let working = tideline_footer_from_app(&mut app, 160)
        .turn_clock
        .expect("working clock");
    assert_eq!(working.0, "working 1m 15s");
    assert_eq!(working.1, ChromeInk::Active);

    // A live sub-agent: the parent turn's clock keeps running, but the word
    // says what it is waiting on (#5906 is the same founder session).
    app.agent_progress
        .insert("agent-a".to_string(), "reading".to_string());
    let subagents = tideline_footer_from_app(&mut app, 160)
        .turn_clock
        .expect("sub-agent clock");
    assert_eq!(subagents.0, "agents underway 1m 15s");
    app.agent_progress.clear();

    // Waiting on the user parks the clock in the waiting ink.
    app.pending_user_input_prompt = Some((
        "tool-call-1".to_string(),
        codewhale_engine::tools::user_input::UserInputRequest {
            require_typed_answers: false,
            questions: Vec::new(),
        },
    ));
    let waiting = tideline_footer_from_app(&mut app, 160)
        .turn_clock
        .expect("waiting clock");
    assert_eq!(waiting.0, "needs you 1m 15s");
    assert_eq!(waiting.1, ChromeInk::Waiting);
    assert_ne!(waiting.1, working.1, "waiting must not read as working");

    app.turn_started_at = None;
    let waiting = tideline_footer_from_app(&mut app, 40).turn_clock;
    assert_eq!(waiting, Some(("needs you".into(), ChromeInk::Waiting)));
}

/// A fresh session says nothing: no turn has run, so there is no clock to
/// state, and a sub-minute total stays quiet rather than rendering a noisy
/// `worked 4s` that immediately ticks.
#[test]
fn a_session_that_has_not_worked_states_no_clock() {
    let mut app = session_app();
    app.ui_locale = codewhale_localization::Locale::En;
    let facts = tideline_footer_from_app(&mut app, 160);
    assert!(facts.turn_clock.is_none());
    assert!(facts.session_clock.is_none());

    app.cumulative_turn_duration = Duration::from_secs(42);
    assert!(
        tideline_footer_from_app(&mut app, 160)
            .session_clock
            .is_none(),
        "under a minute the session total stays quiet"
    );

    // A live turn states its own elapsed from the first second, though — the
    // whole point is telling a stuck turn from a working one.
    app.is_loading = true;
    app.turn_started_at = Some(Instant::now() - Duration::from_secs(3));
    let facts = tideline_footer_from_app(&mut app, 160);
    assert_eq!(
        facts.turn_clock.expect("a live turn always times itself").0,
        "working 3s"
    );
    assert!(
        facts.session_clock.is_none(),
        "the sub-minute total is still quiet"
    );
}

/// Narrow terminals shed the session clock, then the hint, then the counts,
/// and the turn clock only after all of them; neither reading is ever
/// painted half-truncated.
#[test]
fn narrow_widths_keep_the_turn_clock_past_the_hint_and_counts() {
    let fixture = working();
    for w in 8..=160u16 {
        let text = draw(w, 3, &fixture.widget(&UI_THEME));
        let turn = text.contains("working 1m 15s");
        let session = text.contains("worked 41m 12s");
        assert!(
            !session || text.contains("Esc to interrupt"),
            "{w} kept the session clock and dropped the hint: {text}"
        );
        assert!(
            !text.contains("Esc to interrupt") || text.contains("2 agents"),
            "{w} kept the hint and dropped the counts: {text}"
        );
        assert!(
            !text.contains("2 agents") || turn,
            "{w} kept the counts and dropped the turn clock: {text}"
        );
        // Whole readings or none: a clipped duration is a lie.
        assert!(
            !text.contains("working 1m") || turn,
            "{w} painted a half-truncated turn clock: {text}"
        );
        assert!(
            !text.contains("worked 41m") || session,
            "{w} painted a half-truncated session clock: {text}"
        );
    }
}

#[test]
fn a_working_turn_keeps_its_clock_on_narrow_rows() {
    use crate::tui::app::{StatusToast, StatusToastLevel};
    let footer = |width: u16, notice: bool| {
        let mut app = session_app();
        app.ui_locale = codewhale_localization::Locale::En;
        app.approval_mode = codewhale_execpolicy::ApprovalMode::Bypass;
        app.is_loading = true;
        app.turn_started_at = Some(Instant::now() - Duration::from_secs(3));
        if notice {
            app.push_status_toast_record(
                StatusToast::new(
                    "MCP · failed: launch-proof · /mcp",
                    StatusToastLevel::Warning,
                    Some(12_000),
                )
                .with_fallbacks(vec!["MCP · 1 failed · /mcp".to_string()]),
            );
        }
        let facts = tideline_footer_from_app(&mut app, width);
        draw(width, 3, &facts.widget(&app.ui_theme, false))
    };
    for (width, notice, kept) in [
        (
            80u16,
            true,
            vec!["working 3s", "Esc to interrupt", "MCP · 1 failed · /mcp"],
        ),
        (60, true, vec!["working 3s", "MCP · 1 failed · /mcp"]),
        (60, false, vec!["working 3s", "Esc to interrupt"]),
        (40, true, vec!["working 3s"]),
    ] {
        let text = footer(width, notice);
        for needle in kept {
            assert!(text.contains(needle), "{width}: lost {needle}: {text}");
        }
    }
}

#[test]
fn scheduled_count_opens_automations_directly() {
    let mut app = crate::tui::test_support::test_app_with_options(
        crate::tui::test_support::test_tui_options("."),
    );
    app.automation_panel.active_automations = 2;
    let facts = super::tideline_footer_from_app(&mut app, 140);
    assert_eq!(
        facts.count_actions.last(),
        Some(&crate::tui::tideline::InteractionAction::OpenAutomations)
    );
}

#[test]
fn posture_shortcuts_recede_without_changing_count_click_targets() {
    use ratatui::{buffer::Buffer, style::Modifier};
    let fixture = working();
    let mut buf = Buffer::empty(Rect::new(0, 0, 120, 1));
    let targets = render_tideline_footer(buf.area, &mut buf, &fixture.widget(&UI_THEME));
    let text: String = buf.content().iter().map(|cell| cell.symbol()).collect();
    let column = |needle: &str| text[..text.find(needle).unwrap()].chars().count() as u16;
    let label = column("ask");
    let key = column("Shift+Tab to change");
    assert!(buf[(label, 0)].modifier.contains(Modifier::BOLD));
    assert!(!buf[(key, 0)].modifier.contains(Modifier::BOLD));
    assert_eq!(buf[(key, 0)].fg, UI_THEME.text_muted);
    assert_ne!(buf[(label, 0)].fg, buf[(key, 0)].fg);
    assert_eq!(targets.len(), 1);
    let (index, target) = targets[0];
    assert_eq!(index, 0);
    let painted: String = (target.x..target.right())
        .map(|x| buf[(x, 0)].symbol())
        .collect();
    assert_eq!(painted, "2 agents");
}

#[test]
fn a_slow_first_reply_says_so_and_then_names_the_way_out() {
    use crate::tui::model_wait::begin_for_test;
    let mut app = session_app();
    app.ui_locale = codewhale_localization::Locale::En;
    for (waited, clock, hint) in [
        (2, "working 2s", "Esc to interrupt"),
        (5, "waiting for the model 5s", "Esc to interrupt"),
        (
            12,
            "waiting for the model 12s",
            "Esc, then /model to switch",
        ),
    ] {
        app.model_wait = Default::default();
        begin_for_test(&mut app, Duration::from_secs(waited));
        let facts = tideline_footer_from_app(&mut app, 120);
        assert_eq!(facts.turn_clock.expect("live clock").0, clock);
        assert_eq!(facts.hint.expect("one hint").0, hint);
    }

    set_uses(&mut app, ESC_INTERRUPT, 2);
    let uses = app.footer_hint_uses.clone();
    let facts = tideline_footer_from_app(&mut app, 120);
    assert_eq!(
        facts.hint.expect("a long wait still says how to leave").0,
        "Esc, then /model to switch"
    );
    assert_eq!(app.footer_hint_uses, uses);

    app.work_surface.focused = true;
    assert_ne!(
        tideline_footer_from_app(&mut app, 120)
            .hint
            .map(|(hint, _)| hint)
            .as_deref(),
        Some("Esc, then /model to switch")
    );
}

#[test]
fn the_waiting_clock_counts_the_wait_and_not_the_whole_turn() {
    let mut app = session_app();
    app.ui_locale = codewhale_localization::Locale::En;
    crate::tui::model_wait::begin_for_test(&mut app, Duration::from_secs(5));
    app.turn_started_at = Some(std::time::Instant::now() - Duration::from_secs(45));
    let facts = tideline_footer_from_app(&mut app, 120);
    assert_eq!(facts.turn_clock.unwrap().0, "waiting for the model 5s");
    let facts = tideline_footer_from_app(&mut app, 30);
    assert_eq!(facts.turn_clock.unwrap().0, "working 45s");
}

#[test]
fn real_activity_outranks_waiting_for_the_model() {
    let mut app = session_app();
    app.ui_locale = codewhale_localization::Locale::En;
    crate::tui::model_wait::begin_for_test(&mut app, Duration::from_secs(12));
    app.agent_progress
        .insert("agent-a".to_string(), "reading".to_string());
    let facts = tideline_footer_from_app(&mut app, 160);
    assert_eq!(facts.turn_clock.unwrap().0, "agents underway 12s");
    assert_ne!(
        facts.hint.map(|(hint, _)| hint).as_deref(),
        Some("Esc, then /model to switch")
    );
}

#[test]
fn the_waiting_clock_stays_whole_on_narrow_rows() {
    for (width, clock, names_way_out) in [
        (40u16, "working 12s", false),
        (60, "waiting for the model 12s", false),
        (80, "waiting for the model 12s", true),
        (120, "waiting for the model 12s", true),
    ] {
        let mut app = session_app();
        app.ui_locale = codewhale_localization::Locale::En;
        app.approval_mode = codewhale_execpolicy::ApprovalMode::Bypass;
        crate::tui::model_wait::begin_for_test(&mut app, Duration::from_secs(12));
        let facts = tideline_footer_from_app(&mut app, width);
        let text = draw(width, 3, &facts.widget(&app.ui_theme, false));
        assert!(text.contains(clock), "{width}: {text}");
        assert_eq!(
            text.contains("Esc, then /model to switch"),
            names_way_out,
            "{width}: {text}"
        );
        assert_eq!(text.contains("Esc,"), names_way_out, "{width}: {text}");
    }
}
