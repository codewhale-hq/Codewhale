//! The posture bar and the route-identity shedding it shares with the
//! metrics line.
//!
//! Phase changes preserve the composer position. When space is tight,
//! keep the current permission and a way to tell what the session is doing.

use codewhale_ratatui::{PostureBar, PostureFact};
use ratatui::{buffer::Buffer, layout::Rect};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::tui::{
    app::App,
    underwater::{
        LiveActivity, LiveActivityKind, ShellPhase, ShellTier, phase_marker_with_activity,
    },
};
use codewhale_engine::reasoning_preference::ReasoningEffort;
use codewhale_localization::{MessageId, tr};
use codewhale_palette::ChromeInk;

/// One row for the posture facts when no message box is there to hold them.
#[must_use]
pub fn height() -> u16 {
    1
}

/// Route identity for a rail or info line segment, shed field by field until it
/// fits `budget`.
///
/// The old version composed the full `provider · model · effort` label and
/// then `truncate_to_width`'d it to a fixed 24/44/64 columns, which happily
/// rendered `deepseek-v4-flash-prev…`. A clipped model name is worse than no
/// model name: routes share prefixes, so the ellipsis is the rail admitting
/// it will not tell you which model is answering. Shed the qualifiers
/// instead — provider first, then effort — and if the bare model name still
/// does not fit, shed the whole group. `/model` and `/status` own the full
/// route either way.
pub(crate) fn route_identity_fields(
    app: &App,
    tier: ShellTier,
    budget: usize,
) -> Option<Vec<RouteIdentityField>> {
    let (provider, model) = app.effective_route_identity_display();
    // A route that cannot prove its effective tier states no effort field
    // rather than `high→effective unavailable` (#5950): a placeholder that
    // can never resolve is noise, not a reading. First-party routes keep
    // their tier and `req→eff` labels.
    // Labeled, so a bare "max" never sits on the row unexplained (mark 8).
    let effort = app
        .provable_reasoning_effort_label()
        .filter(|level| level != ReasoningEffort::Auto.short_label())
        .map(|level| {
            app.tr(MessageId::InfoLineThinking)
                .replace("{level}", &level)
        })
        .unwrap_or_default();
    if model.is_empty() {
        return None;
    }
    let field = |kind, text: String| RouteIdentityField { kind, text };
    let mut candidates: Vec<Vec<RouteIdentityField>> = Vec::new();
    if tier != ShellTier::Compact && !provider.is_empty() {
        // The smallest shell never repeats the provider: model and effort are
        // the two facts that change what comes back.
        let mut fields = vec![
            field(RouteFieldKind::Provider, provider),
            field(RouteFieldKind::Model, model.clone()),
        ];
        if !effort.is_empty() {
            fields.push(field(RouteFieldKind::Effort, effort.clone()));
        }
        candidates.push(fields);
    }
    if !effort.is_empty() {
        candidates.push(vec![
            field(RouteFieldKind::Model, model.clone()),
            field(RouteFieldKind::Effort, effort),
        ]);
    }
    candidates.push(vec![field(RouteFieldKind::Model, model)]);
    candidates.into_iter().find(|fields| {
        let width = fields.iter().map(|field| field.text.width()).sum::<usize>()
            + fields.len().saturating_sub(1) * ITEM_SEPARATOR_WIDTH;
        width <= budget
    })
}

/// Which route fact a rendered field is. The info line needs this to send a
/// click to the surface that owns the fact the user pointed at: the provider
/// name to `/provider`, the model and its effort tier to `/model`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RouteFieldKind {
    Provider,
    Model,
    Effort,
}

/// One rendered route field: what it says, and what it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RouteIdentityField {
    pub kind: RouteFieldKind,
    pub text: String,
}

/// The info line's route budget: reserve 60 columns for other metrics, with
/// a floor that grows from 24 to 32 columns with half the row's width. This
/// keeps longer effort labels at 80 columns without crowding narrower rows.
///
/// One owner. The rule used to be written out at the call site in
/// `ui/frame.rs` and copied again into two tests with a comment pointing
/// back at the original, which is how a shed rule drifts.
pub(crate) fn info_route_budget(width: u16) -> usize {
    let width = usize::from(width);
    width.saturating_sub(60).max((width / 2).clamp(24, 32))
}

pub(crate) fn bare_model_reading(
    model: String,
    width: u16,
    context: Option<(&str, &str)>,
) -> String {
    let Some((label, reading)) = context else {
        return model;
    };
    let context_width = label.width() + 1 + reading.width();
    if model.width() + ITEM_SEPARATOR_WIDTH + context_width > usize::from(width) {
        "/model".to_owned()
    } else {
        model
    }
}

/// Split a notice at its joints, coarsest first.
///
/// A rail notice is prose, and prose has joints. Cutting at a joint keeps
/// every word that survives true; cutting mid-phrase and hanging an ellipsis
/// off the end only advertises that the row lost the argument. Sentence stops
/// are the joint we want; the inner marks are the fallback for a one-sentence
/// notice that is still too long for a narrow rail — losing the second half
/// of `Auto-denied exec_shell: denied earlier` beats losing the warning.
fn notice_clauses<'a>(text: &'a str, marks: &[char]) -> Vec<&'a str> {
    let mut clauses = Vec::new();
    let mut start = 0usize;
    let mut chars = text.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        if !marks.contains(&ch) {
            continue;
        }
        // Full-width marks carry no trailing space, so they break on sight.
        // Other marks only break before whitespace, which keeps `0.9.11`,
        // `docs/TELEMETRY.md`, and `https://…` in one piece.
        let breaks =
            ch.width() == Some(2) || chars.peek().is_none_or(|(_, next)| next.is_whitespace());
        if !breaks {
            continue;
        }
        // `1.` opening a numbered step is a list ordinal, not a sentence
        // stop — breaking there leaves the toast ending on a bare `1.`
        // (the send-blocked clip: `…not found. 1.`). Only the pure
        // number-and-stop shape is exempt; `Version 1.` still ends a clause.
        if ch == '.'
            && text[start..idx].trim().bytes().all(|b| b.is_ascii_digit())
            && !text[start..idx].trim().is_empty()
        {
            continue;
        }
        let end = idx + ch.len_utf8();
        let clause = text[start..end].trim();
        if !clause.is_empty() {
            clauses.push(clause);
        }
        start = end;
    }
    let rest = text[start..].trim();
    if !rest.is_empty() {
        clauses.push(rest);
    }
    clauses
}

/// Sentence stops — the joint a notice prefers to be cut at.
const SENTENCE_MARKS: [char; 7] = ['.', '!', '?', '…', '。', '！', '？'];
/// Inner joints, used only when one sentence still will not fit the rail.
const CLAUSE_MARKS: [char; 8] = [';', ':', ',', '—', '；', '：', '，', '、'];

fn join_while_fitting(clauses: &[&str], budget: usize) -> Option<String> {
    let mut fitted = String::new();
    for clause in clauses {
        // A full-width stop already carries its own breathing room; putting
        // a Latin space after `。` is a typographic accent in the wrong
        // language.
        let space =
            usize::from(!fitted.is_empty() && !fitted.ends_with(|ch: char| ch.width() == Some(2)));
        let candidate = fitted.width() + space + clause.width();
        if candidate > budget {
            break;
        }
        if space == 1 {
            fitted.push(' ');
        }
        fitted.push_str(clause);
    }
    // A phrase that ends on `:` or `;` is still telling you more is coming —
    // the same lie an ellipsis tells. Cut the mark and let the phrase stand.
    let fitted = fitted
        .trim_end_matches(|ch| CLAUSE_MARKS.contains(&ch) || ch == ' ')
        .to_string();
    (!fitted.is_empty()).then_some(fitted)
}

/// Fit a notice into `budget` by dropping whole trailing clauses.
///
/// Returns `None` only when not even the first inner phrase fits and the
/// notice is not urgent; an urgent notice is truncated rather than dropped.
/// Notices get first call on the row: identity and the ledger chips have
/// already stood down by the time this is asked, and the key hints stand down
/// after it if that is what the notice needs.
fn fit_notice(text: &str, budget: usize, urgent: bool) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || budget == 0 {
        return None;
    }
    if text.width() <= budget {
        return Some(text.to_string());
    }
    let sentences = notice_clauses(text, &SENTENCE_MARKS);
    if let Some(fitted) = join_while_fitting(&sentences, budget) {
        return Some(fitted);
    }
    let first = sentences.first().copied().unwrap_or(text);
    let clauses = notice_clauses(first, &CLAUSE_MARKS);
    let Some(fitted) = join_while_fitting(&clauses, budget) else {
        return if urgent {
            truncate_notice(text, budget)
        } else {
            None
        };
    };
    // A one-word label whose value was shed is not a notice, it is a false
    // one: `Thinking: high → max · model qwen` cut to `Thinking` sat in an
    // idle footer reading as if a turn were thinking (experience mark 8).
    // A phrase before the colon (`Auto-denied exec_shell`) still stands.
    let bare_label = clauses
        .first()
        .is_some_and(|label| label.ends_with([':', '：']))
        && !fitted.contains(char::is_whitespace);
    if bare_label {
        return if urgent {
            truncate_notice(text, budget)
        } else {
            None
        };
    }
    Some(fitted)
}

fn truncate_notice(text: &str, budget: usize) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || budget == 0 {
        return None;
    }
    let truncated = codewhale_tui_kit::ui_text::semantic_truncate(text, budget);
    if truncated.is_empty() || truncated == "…" {
        return None;
    }
    Some(truncated)
}

/// Map the boot surface's typed severity through the same semantic palette as
/// every other footer fact. Keeping this conversion closed makes the plugin
/// warning/failure distinction testable without guessing from its text.
fn boot_activity_ink(level: crate::tui::session_boot::SessionBootActivityLevel) -> ChromeInk {
    match level {
        crate::tui::session_boot::SessionBootActivityLevel::Active => ChromeInk::Active,
        crate::tui::session_boot::SessionBootActivityLevel::Attention => ChromeInk::Attention,
        crate::tui::session_boot::SessionBootActivityLevel::Failure => ChromeInk::Failure,
    }
}

/// Pick the notice a band owes its row to right now, if any. Shared by the
/// classic activity band and the Tideline merged footer so the two can never
/// disagree about which toast is live. Completion may land in the same event
/// drain as an approval denial: unresolved Warning/Error receipts stay
/// visible after `done`, only routine informational copy yields.
fn fit_notice_candidates(
    text: &str,
    fallbacks: &[String],
    budget: usize,
    urgent: bool,
) -> Option<String> {
    if text.trim().width() <= budget {
        return fit_notice(text, budget, urgent);
    }
    if let Some(candidate) = fallbacks
        .iter()
        .map(|item| item.trim())
        .find(|item| !item.is_empty() && item.width() <= budget)
    {
        return Some(candidate.to_string());
    }
    fit_notice(text, budget, urgent)
}

fn selected_notice(
    status_toast: Option<crate::tui::app::StatusToast>,
    phase_label: &str,
) -> Option<(String, Vec<String>, ChromeInk, bool)> {
    status_toast
        .filter(|toast| !toast.text.trim().is_empty() && toast.text.trim() != phase_label)
        .map(|toast| {
            let urgent = matches!(
                toast.level,
                crate::tui::app::StatusToastLevel::Warning
                    | crate::tui::app::StatusToastLevel::Error
            );
            (
                toast.text.clone(),
                toast.fallback_texts.clone(),
                toast.level.ink(),
                urgent,
            )
        })
}

/// Provider/model fields retain their internal separator width when shed.
const ITEM_SEPARATOR_WIDTH: usize = 3;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::app::TuiOptions;
    use codewhale_runtime::config::Config;
    use std::path::PathBuf;

    fn test_app() -> App {
        App::new(
            TuiOptions {
                model: "deepseek-v4-flash".to_string(),
                ..crate::tui::test_support::test_tui_options(PathBuf::from("."))
            },
            &Config::default(),
        )
    }

    #[test]
    fn done_footer_preserves_unresolved_notice_behind_later_routine_info() {
        use crate::tui::app::StatusToastLevel;
        for (level, ink) in [
            (StatusToastLevel::Warning, ChromeInk::Attention),
            (StatusToastLevel::Error, ChromeInk::Failure),
        ] {
            let mut app = test_app();
            app.runtime_turn_status = Some("completed".into());
            app.push_status_toast("Unresolved issue", level, Some(12_000));
            app.push_status_toast("Routine update", StatusToastLevel::Info, Some(5_000));
            assert_eq!(ShellPhase::from_app(&app), ShellPhase::Done);
            assert!(
                app.history.is_empty(),
                "the transcript must not satisfy this fixture"
            );
            let facts = tideline_footer_from_app(&mut app, 140);
            assert_eq!(facts.right, Some(("Unresolved issue".into(), ink)));
            let mut buf = Buffer::empty(Rect::new(0, 0, 140, 1));
            render_tideline_footer(
                Rect::new(0, 0, 140, 1),
                &mut buf,
                &facts.widget(&app.ui_theme, false),
            );
            let text: String = buf.content.iter().map(|cell| cell.symbol()).collect();
            assert!(text.contains("Unresolved issue"), "{text}");
            assert!(!text.contains("Routine update"));
        }
    }

    #[test]
    fn boot_activity_levels_keep_plugin_attention_and_failure_distinct() {
        use crate::tui::session_boot::SessionBootActivityLevel;

        assert_eq!(
            boot_activity_ink(SessionBootActivityLevel::Active),
            ChromeInk::Active
        );
        assert_eq!(
            boot_activity_ink(SessionBootActivityLevel::Attention),
            ChromeInk::Attention
        );
        assert_eq!(
            boot_activity_ink(SessionBootActivityLevel::Failure),
            ChromeInk::Failure
        );
    }

    #[test]
    fn notice_clauses_split_on_sentences_and_keep_versions_and_paths_whole() {
        assert_eq!(
            notice_clauses(
                "Counts are on. Code is never collected. See docs/T.md",
                &SENTENCE_MARKS
            ),
            vec![
                "Counts are on.",
                "Code is never collected.",
                "See docs/T.md"
            ]
        );
        assert_eq!(
            notice_clauses("Updated to 0.9.11 from 0.9.10", &SENTENCE_MARKS),
            vec!["Updated to 0.9.11 from 0.9.10"]
        );
        // Full-width stops carry no trailing space, so they break on sight.
        assert_eq!(
            notice_clauses(
                "匿名の利用回数は有効です。会話とコードは収集されません。",
                &SENTENCE_MARKS
            ),
            vec![
                "匿名の利用回数は有効です。",
                "会話とコードは収集されません。"
            ]
        );
        // A colon inside a URL is not a joint.
        assert_eq!(
            notice_clauses("Docs: https://example.test/x", &CLAUSE_MARKS),
            vec!["Docs:", "https://example.test/x"]
        );
    }

    #[test]
    fn shed_clauses_rejoin_without_a_latin_space_after_a_full_width_stop() {
        const JA: &str = "匿名の利用状況集計はオンです。会話やコードは一切収集しません。/settings で変更できます。スキーマ: docs/TELEMETRY.md";
        let clauses = notice_clauses(JA, &SENTENCE_MARKS);
        let joined = join_while_fitting(&clauses, 200).expect("fits");
        assert!(!joined.contains("。 "), "{joined:?}");
        assert!(joined.ends_with("docs/TELEMETRY.md"), "{joined:?}");
    }

    #[test]
    fn a_notice_sheds_whole_clauses_and_never_dangles() {
        const NOTICE: &str = "Usage reporting is on. Conversations and code are never collected. Change this in /settings; schema: docs/TELEMETRY.md";
        assert_eq!(fit_notice(NOTICE, 200, false).as_deref(), Some(NOTICE));
        assert_eq!(
            fit_notice(NOTICE, 80, false).as_deref(),
            Some("Usage reporting is on. Conversations and code are never collected.")
        );
        assert_eq!(
            fit_notice(NOTICE, 40, false).as_deref(),
            Some("Usage reporting is on.")
        );
        assert_eq!(fit_notice("   ", 40, false), None);
    }

    /// Experience mark 8: a `/model` thinking change on a narrow rail used to
    /// shed to a bare `Thinking`, which read as a live indicator with nothing
    /// running. A label whose value cannot fit says nothing instead.
    #[test]
    fn a_label_never_sheds_to_a_bare_word_that_reads_as_activity() {
        let notice = "Thinking: high → max · model deepseek-v4-flash";
        assert_eq!(fit_notice(notice, 40, false), None);
        assert_eq!(
            fit_notice("思考：高 → 最高 · 模型 deepseek-v4-flash", 12, false),
            None
        );
        // Room for the whole reading keeps it whole.
        assert_eq!(fit_notice(notice, 60, false).as_deref(), Some(notice));
        // A phrase before the colon is still a notice on its own.
        assert_eq!(
            fit_notice(
                "Auto-denied exec_shell: denied earlier this turn",
                30,
                false
            )
            .as_deref(),
            Some("Auto-denied exec_shell")
        );
    }

    /// The failure this caught: a one-sentence warning longer than the row
    /// used to have no sentence joint to shed at, so the rail dropped the
    /// whole warning. Inner joints are the fallback, and the phrase that
    /// survives never ends on a `:` or `;` — that mark says "more is coming"
    /// as loudly as an ellipsis does.
    #[test]
    fn a_clause_less_warning_sheds_at_inner_joints_rather_than_vanishing() {
        const WARNING: &str =
            "Auto-denied exec_shell: denied earlier; restart Codewhale to re-enable it.";
        assert_eq!(fit_notice(WARNING, 120, false).as_deref(), Some(WARNING));
        assert_eq!(
            fit_notice(WARNING, 60, false).as_deref(),
            Some("Auto-denied exec_shell: denied earlier")
        );
        assert_eq!(
            fit_notice(WARNING, 30, false).as_deref(),
            Some("Auto-denied exec_shell")
        );
    }

    #[test]
    fn urgent_cjk_notice_with_ascii_space_keeps_trailing_cjk_within_budget() {
        let notice = "已连接 MCP 服务器并加载全部工具列表";
        let fitted = fit_notice(notice, 24, true).expect("urgent CJK notice must fit");
        assert!(
            fitted.width() <= 24,
            "truncated notice exceeded budget: {fitted:?} (width {})",
            fitted.width()
        );
        // Previously `rfind(char::is_whitespace)` cut back to the space after
        // "MCP", discarding the entire trailing CJK phrase ("已连接 MCP…").
        assert!(
            fitted.contains("服务器"),
            "early ASCII space must not discard trailing CJK text: {fitted:?}"
        );
        assert!(fitted.ends_with('…'), "{fitted:?}");
        // When no content character fits before the ellipsis, return None.
        assert_eq!(fit_notice(notice, 2, true), None);
    }

    #[test]
    fn footer_keeps_diagnostics_on_demand() {
        use codewhale_runtime::config::StatusItem;
        let mut items = StatusItem::default_footer();
        items.retain(|item| *item != StatusItem::Workspace);
        assert_eq!(
            items,
            vec![
                StatusItem::Mode,
                StatusItem::Model,
                StatusItem::ContextPercent,
                StatusItem::Cost
            ]
        );
        assert_eq!(
            codewhale_runtime::config::StatusItem::from_key("session_metrics"),
            Some(codewhale_runtime::config::StatusItem::SessionMetrics)
        );
    }

    /// The route identity (the info line Model segment's value) sheds whole
    /// fields — provider first, then the effort label — and stands down
    /// entirely rather than clip a model name. Ported from the identity
    /// band to `route_identity_fields`, the live shedding authority the
    /// info line calls with the same budget rule.
    #[test]
    fn route_identity_sheds_qualifiers_before_it_would_clip_a_model_name() {
        let model = "deepseek-v4-flash-preview-2026-05-01";
        let mut app = App::new(
            TuiOptions {
                model: model.to_string(),
                ..crate::tui::test_support::test_tui_options(PathBuf::from("."))
            },
            &Config::default(),
        );
        app.ui_locale = codewhale_localization::Locale::En;

        // Use the info line's own budget rule, including its adaptive floor.
        let fields = |width: u16| {
            route_identity_fields(
                &app,
                ShellTier::for_chrome_width(width),
                info_route_budget(width),
            )
        };

        let wide = fields(140).expect("wide budget keeps the route");
        assert!(
            wide.iter().any(|f| f.text.contains("DeepSeek"))
                && wide.iter().any(|f| f.text == model),
            "{wide:?}"
        );

        // Below the group's width the provider sheds first; the model stays
        // whole or the whole group stands down — never a clipped name.
        for width in [30u16, 34, 40, 46, 50, 60] {
            let shed = fields(width).unwrap_or_default();
            for field in &shed {
                assert!(
                    !field.text.contains('…'),
                    "{width} dangled a clipped field: {shed:?}"
                );
            }
            if shed.iter().any(|f| f.text.contains("deepseek-v4-flash-p")) {
                assert!(
                    shed.iter().any(|f| f.text == model),
                    "{width} clipped the model name: {shed:?}"
                );
            }
        }
    }

    /// A named custom route can carry a long provider identity next to a
    /// long model id; whole fields shed (provider first, effort label next)
    /// and neither name is ever clipped. Ported from the identity band to
    /// `route_identity_fields`.
    #[test]
    fn unproven_effort_keeps_named_provider_when_the_route_fits() {
        let mut app = test_app();
        app.set_provider_identity(codewhale_config::ProviderKind::Custom, "lab-gateway");
        app.model = "unlisted-model".to_string();
        assert!(app.provable_reasoning_effort_label().is_none());
        let fields = route_identity_fields(&app, ShellTier::for_chrome_width(160), 100).unwrap();
        assert_eq!(
            fields.iter().map(|field| field.kind).collect::<Vec<_>>(),
            vec![RouteFieldKind::Provider, RouteFieldKind::Model]
        );
        assert_eq!(fields[0].text, "lab-gateway");
        assert_eq!(fields[1].text, "unlisted-model");
        let compact = route_identity_fields(&app, ShellTier::Compact, 100).unwrap();
        assert_eq!(compact.len(), 1);
        assert_eq!(compact[0].kind, RouteFieldKind::Model);
        let narrow = route_identity_fields(&app, ShellTier::for_chrome_width(160), 14).unwrap();
        assert_eq!(narrow.len(), 1);
        assert_eq!(narrow[0].text, "unlisted-model");
    }

    #[test]
    fn an_unresolved_auto_effort_paints_nothing_while_a_chosen_level_shows() {
        let mut app = test_app();
        app.ui_locale = codewhale_localization::Locale::En;
        app.set_provider_identity(codewhale_config::ProviderKind::Openai, "openai");
        app.active_route_base_url = "https://api.openai.com/v1".to_string();
        app.model = "gpt-5.6".to_string();
        app.auto_model = false;
        app.last_effective_reasoning_effort = None;
        let effort = |app: &App| {
            route_identity_fields(app, ShellTier::for_chrome_width(160), 100)
                .unwrap()
                .into_iter()
                .find(|field| field.kind == RouteFieldKind::Effort)
                .map(|field| field.text)
        };
        app.reasoning_effort = ReasoningEffort::Auto;
        assert_eq!(app.reasoning_effort_display_label(), "auto");
        assert_eq!(effort(&app), None);
        app.reasoning_effort = ReasoningEffort::High;
        assert_eq!(effort(&app).as_deref(), Some("thinking: high"));
    }

    #[test]
    fn long_custom_route_names_shed_whole_fields_across_width_tiers() {
        let model = "deepseek-v4-flash-vision-preview-2026-08-01";
        let mut app = test_app();
        app.ui_locale = codewhale_localization::Locale::En;
        app.set_provider_identity(
            codewhale_config::ProviderKind::Custom,
            "acme-research-gateway-eu-central",
        );
        app.model = model.to_string();

        for width in [30u16, 40, 50, 60, 70, 80, 160] {
            let shed = route_identity_fields(
                &app,
                ShellTier::for_chrome_width(width),
                info_route_budget(width),
            )
            .unwrap_or_default();
            for field in &shed {
                assert!(
                    !field.text.contains('…'),
                    "{width} dangled a clipped field: {shed:?}"
                );
            }
            if shed
                .iter()
                .any(|f| f.text.contains("deepseek-v4-flash-vision"))
            {
                assert!(
                    shed.iter().any(|f| f.text == model),
                    "{width} clipped the model name: {shed:?}"
                );
            }
            assert!(
                !shed
                    .iter()
                    .any(|f| f.text.contains("acme-research-gateway-eu-c")
                        && f.text != "acme-research-gateway-eu-central"),
                "{width} clipped the provider name: {shed:?}"
            );
        }
    }
}

// Mark the permission dial with a visible glyph so the current setting
// remains identifiable without color (#5796).
//
// Keep elapsed time visible when the active turn scrolls out of sight (#5914).

pub struct TidelineFooter<'a> {
    pub theme: &'a codewhale_palette::UiTheme,
    /// Permission dial chip (`Ask` / `Accept Edits` / `Plan` / `Auto-Review` /
    /// `Full Access`, plus the filesystem scope notice when it deviates) in
    /// its ink. Never sheds.
    pub permission_chip: (&'a str, codewhale_palette::ChromeInk),
    /// The permission key, when the binding is live for the current focus:
    /// `Shift+Tab to change`, or the bare chord once learned. Painted after
    /// the chip in hint ink.
    pub permission_key: Option<&'a str>,
    /// The turn half of the working clock (`working 1m 15s`): what the
    /// session is doing right now, including a pending decision between timed turns.
    pub turn_clock: Option<(&'a str, codewhale_palette::ChromeInk)>,
    /// Live counts (`2 agents`, `1 task`) in their own inks, joined with
    /// `, `.
    pub counts: &'a [(String, ChromeInk)],
    /// The session half of the working clock (`worked 41m 12s`): how long
    /// this session has actually worked — the reading the founder went
    /// looking for and could not find (#5914). Outlives the turn half, and
    /// sheds before the hint and the counts. `None` until the session has
    /// worked a minute, and while it would repeat the turn reading (#6041).
    pub session_clock: Option<(&'a str, codewhale_palette::ChromeInk)>,
    /// The one hint that applies right now (`Esc to interrupt`).
    pub hint: Option<(&'a str, codewhale_palette::ChromeInk)>,
    /// The context percentage determines when the cap warning outranks `hint`.
    pub context_percent: u8,
    /// Pinned right: a live notice (status toast / boot activity chip) or
    /// the remote-control state.
    pub right: Option<(&'a str, codewhale_palette::ChromeInk)>,
    pub ascii_safe: bool,
    pub locale: codewhale_localization::Locale,
    /// `tui.posture_bar = "compact"` (#5950): start the shed ladder at
    /// the kit's compact rung instead of rung 0, so the row states its posture —
    /// the permission dial chip, and the cap warning when it is owed —
    /// and nothing live. Width sheds the rest exactly as it always did.
    pub compact: bool,
    working_glow: Option<(
        codewhale_ratatui::Caps,
        std::time::Duration,
        codewhale_ratatui::MotionMode,
    )>,
}

impl<'a> TidelineFooter<'a> {
    #[must_use]
    pub fn new(
        theme: &'a codewhale_palette::UiTheme,
        permission_chip: (&'a str, codewhale_palette::ChromeInk),
    ) -> Self {
        Self {
            theme,
            permission_chip,
            permission_key: None,
            turn_clock: None,
            counts: &[],
            session_clock: None,
            hint: None,
            context_percent: 0,
            right: None,
            ascii_safe: false,
            locale: codewhale_localization::Locale::En,
            compact: false,
            working_glow: None,
        }
    }

    #[must_use]
    pub fn locale(mut self, locale: codewhale_localization::Locale) -> Self {
        self.locale = locale;
        self
    }

    #[must_use]
    pub fn permission_key(mut self, key: Option<&'a str>) -> Self {
        self.permission_key = key;
        self
    }

    #[must_use]
    pub fn turn_clock(mut self, clock: Option<(&'a str, codewhale_palette::ChromeInk)>) -> Self {
        self.turn_clock = clock;
        self
    }

    #[must_use]
    pub fn session_clock(mut self, clock: Option<(&'a str, codewhale_palette::ChromeInk)>) -> Self {
        self.session_clock = clock;
        self
    }

    #[must_use]
    pub fn counts(mut self, counts: &'a [(String, ChromeInk)]) -> Self {
        self.counts = counts;
        self
    }

    #[must_use]
    pub fn hint(mut self, hint: Option<(&'a str, codewhale_palette::ChromeInk)>) -> Self {
        self.hint = hint;
        self
    }

    #[must_use]
    pub fn context_percent(mut self, percent: u8) -> Self {
        self.context_percent = percent;
        self
    }

    #[must_use]
    pub fn right(mut self, right: Option<(&'a str, codewhale_palette::ChromeInk)>) -> Self {
        self.right = right;
        self
    }

    #[must_use]
    pub fn ascii_safe(mut self, ascii_safe: bool) -> Self {
        self.ascii_safe = ascii_safe;
        self
    }

    #[must_use]
    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }

    pub(crate) fn working_glow(
        mut self,
        glow: Option<(
            codewhale_ratatui::Caps,
            std::time::Duration,
            codewhale_ratatui::MotionMode,
        )>,
    ) -> Self {
        self.working_glow = glow;
        self
    }

    pub(crate) fn working_clock_visible(&self, area: Rect) -> bool {
        self.kit()
            .turn_clock_hitbox(area, &crate::tui::infoline::source_theme(self.ascii_safe))
            .is_some()
    }

    fn kit(&self) -> PostureBar<'_> {
        use crate::tui::infoline::ink_role;
        let mut bar = PostureBar::new(self.permission_chip.0)
            .permission_role(ink_role(self.permission_chip.1))
            .context_percent(self.context_percent)
            .cap_warning(tr(self.locale, MessageId::PostureDepthWarn))
            .compact(self.compact && !self.permission_chip.0.is_empty());
        bar.permission_key = self.permission_key.map(Into::into);
        bar.turn_clock = self.turn_clock.map(posture_fact);
        bar.awaiting_decision = self
            .turn_clock
            .is_some_and(|(_, ink)| ink == ChromeInk::Waiting);
        if !self.compact {
            bar.counts = self
                .counts
                .iter()
                .map(|(text, ink)| PostureFact::new(text.as_str(), ink_role(*ink)))
                .collect();
            bar.session_clock = self.session_clock.map(posture_fact);
            bar.hint = self.hint.map(posture_fact);
        }
        bar.right = self.right.map(posture_fact);
        bar
    }
}

fn posture_fact((text, ink): (&str, ChromeInk)) -> PostureFact<'_> {
    PostureFact::new(text, crate::tui::infoline::ink_role(ink))
}

/// Paint the posture bar and return each live count's exact visible cells.
/// The kit owns the one shared shedding, projection, clipping and pointer
/// layout. Engine facts, localized text, clock lifecycle, live theme and
/// action routing remain with the callers.
pub fn render_tideline_footer(
    area: Rect,
    buf: &mut Buffer,
    footer: &TidelineFooter<'_>,
) -> Vec<(usize, Rect)> {
    use crate::tui::infoline::{paint_native_row, source_theme};
    let area = area.intersection(buf.area);
    let bar = footer.kit();
    let count_rects = bar.count_hitboxes(area, &source_theme(footer.ascii_safe));
    paint_native_row(&bar, area, buf, footer.theme, footer.ascii_safe);
    if let Some((mut caps, elapsed, motion)) = footer.working_glow
        && let Some((label, _)) = footer.turn_clock
        && let Some(clock_area) = bar.turn_clock_hitbox(area, &source_theme(footer.ascii_safe))
        && let Some(appearance) =
            codewhale_ratatui::detect::appearance_for_background(footer.theme.footer_bg)
    {
        caps.appearance = appearance;
        let theme = codewhale_ratatui::Theme::new(caps);
        codewhale_ratatui::paint_working_glow_oklab(
            buf,
            clock_area,
            label,
            elapsed,
            codewhale_ratatui::MotionPolicy::new(motion, &theme),
            footer.theme.text_body,
            footer.theme.footer_bg,
        );
    }
    count_rects
}

/// Owned posture facts, built from real `App` state at render time and lent
/// to [`TidelineFooter`] for painting.
pub(crate) struct TidelineFooterFacts {
    pub permission_chip: (String, codewhale_palette::ChromeInk),
    /// `Shift+Tab to change`, localized, while the binding is live; the bare
    /// chord once learned or during a turn.
    pub permission_key: Option<String>,
    pub turn_clock: ClockReading,
    pub counts: Vec<(String, ChromeInk)>,
    pub session_clock: ClockReading,
    /// The action each entry of `counts` runs when clicked — same
    /// length, same order.
    pub count_actions: Vec<crate::tui::tideline::InteractionAction>,
    pub hint: Option<(String, codewhale_palette::ChromeInk)>,
    pub context_percent: u8,
    pub right: Option<(String, codewhale_palette::ChromeInk)>,
    pub locale: codewhale_localization::Locale,
}

fn names_a_tool(words: &str, message: &str) -> bool {
    let (before, after) = message.split_once("{tool}").unwrap_or((message, ""));
    let cut = words.trim_end_matches('…');
    let Some(rest) = cut.strip_prefix(before) else {
        return cut != words && before.starts_with(cut);
    };
    if cut == words {
        return rest.ends_with(after);
    }
    before.chars().count() > 3
        || rest
            .char_indices()
            .any(|(at, _)| at > 0 && after.starts_with(&rest[at..]))
}

impl TidelineFooterFacts {
    pub(crate) fn settle_in_foot(&mut self, app: &App) {
        let work_is_shown = app.shore.says_work();
        if work_is_shown {
            self.turn_clock = None;
            self.session_clock = None;
        }
        if work_is_shown && app.shore.counts_agents() {
            let agents = self.count_actions.iter().position(|action| {
                *action
                    == crate::tui::tideline::InteractionAction::ShowDockPanel(
                        crate::tui::work_surface::RailPanel::Agents,
                    )
            });
            if let Some(index) = agents {
                self.counts.remove(index);
                self.count_actions.remove(index);
            }
        }
        if work_is_shown && ShellPhase::from_app(app) == ShellPhase::Approval {
            self.counts.truncate(self.count_actions.len());
            let asks = tr(self.locale, MessageId::NotificationApprovalNeeded);
            self.right = self
                .right
                .take()
                .filter(|(words, _)| !names_a_tool(words, &asks));
        }
        self.right = self
            .right
            .take()
            .filter(|(words, _)| {
                !work_is_shown
                    || codewhale_engine::core::events::status_visibility(words)
                        == codewhale_engine::core::events::StatusVisibility::User
            })
            .or_else(|| {
                let full = codewhale_runtime::config::ChromeRowPreset::Full;
                self.hint.take().filter(|_| app.posture_bar == full)
            });
        self.hint = None;
    }

    pub(crate) fn make_room(&self, area: Rect, buf: &mut Buffer) -> bool {
        let left: usize = [&self.turn_clock, &self.session_clock]
            .into_iter()
            .flatten()
            .chain(&self.counts)
            .map(|(words, _)| words.width() + ITEM_SEPARATOR_WIDTH)
            .sum();
        let full = self.context_percent >= 80;
        if left == 0 && self.right.is_none() && !full {
            return false;
        }
        let taken = area
            .positions()
            .find(|at| !buf[*at].symbol().trim().is_empty())
            .map_or(area.right(), |at| at.x);
        if self.right.is_some() || full || usize::from(taken - area.x) < left {
            for at in area.positions() {
                let ground = buf[at].bg;
                buf[at].reset();
                buf[at].set_bg(ground);
            }
        }
        true
    }

    /// Borrow the facts as the deterministic widget's input.
    pub(crate) fn widget<'a>(
        &'a self,
        theme: &'a codewhale_palette::UiTheme,
        ascii_safe: bool,
    ) -> TidelineFooter<'a> {
        let borrow = |chip: &'a Option<(String, ChromeInk)>| {
            chip.as_ref().map(|(text, ink)| (text.as_str(), *ink))
        };
        TidelineFooter::new(
            theme,
            (self.permission_chip.0.as_str(), self.permission_chip.1),
        )
        .permission_key(self.permission_key.as_deref())
        .turn_clock(borrow(&self.turn_clock))
        .counts(&self.counts)
        .session_clock(borrow(&self.session_clock))
        .hint(borrow(&self.hint))
        .context_percent(self.context_percent)
        .right(borrow(&self.right))
        .ascii_safe(ascii_safe)
        .locale(self.locale)
    }
}

/// The session has to have worked this long before the bar states a total.
/// A fresh launch that says `worked 4s` is furniture, not information; the
/// classic footer's `worked` chip used the same floor (#448).
const CLOCK_SESSION_FLOOR_SECS: u64 = 60;
const WAITING_CLOCK_SPARE: usize = 14;

/// One half of the working clock: its text and the ink that says whether the
/// clock is running. `None` when that half has nothing true to say.
pub(crate) type ClockReading = Option<(String, ChromeInk)>;

/// The working clock (#5914), as its two halves — `(turn, session)`.
///
/// * the **turn** reading is `{phase_label} {elapsed}` — the phase word is
///   the transcript's own, so `working 1m 15s` and `waiting on you 1m 15s`
///   and `sub-agents underway 1m 15s` all say what the clock is counting.
///   A duration alone cannot distinguish a session producing tokens from one
///   parked on a tool, a sub-agent, or an unanswered prompt. A pending decision
///   without a turn clock carries its phase label alone.
/// * the **session** reading is the classic `worked {elapsed}` chip (#448):
///   `App::cumulative_turn_duration` (the sum of finished turns) plus the
///   live turn, so it ticks continuously and never jumps at `TurnComplete`.
///   It is model work, not wall clock since launch — an idle TUI does not
///   claim to have been working. Quiet ink while no turn is running, because
///   the clock is stopped. Suppressed while it would repeat the turn
///   reading — on a session's first turn the two are the same duration
///   (#6041); it returns as soon as a finished turn makes the totals
///   different.
pub(crate) fn working_clock(
    app: &App,
    phase: ShellPhase,
    phase_label: &str,
) -> (ClockReading, ClockReading) {
    let turn = app.turn_started_at.map(|started| started.elapsed());
    let ink = match phase {
        ShellPhase::Waiting | ShellPhase::Approval => ChromeInk::Waiting,
        ShellPhase::Failed => ChromeInk::Attention,
        _ => ChromeInk::Active,
    };
    let turn_clock = turn
        .map(|turn| {
            (
                format!(
                    "{phase_label} {}",
                    codewhale_command_contract::elapsed::format_elapsed_secs(turn.as_secs())
                ),
                ink,
            )
        })
        .or_else(|| {
            matches!(phase, ShellPhase::Waiting | ShellPhase::Approval)
                .then(|| (phase_label.to_owned(), ink))
        });
    let worked = app
        .cumulative_turn_duration
        .saturating_add(turn.unwrap_or_default());
    // #6041: on a session's first turn there is no finished-turn total, so
    // the session reading would print the same duration the turn reading
    // already carries. The turn half names what is happening; the worked
    // chip earns its place only once a finished turn makes it a different
    // number.
    let repeats_turn = turn.is_some_and(|turn| turn.as_secs() == worked.as_secs());
    let session_clock =
        (worked.as_secs() >= CLOCK_SESSION_FLOOR_SECS && !repeats_turn).then(|| {
            (
                tr(app.ui_locale, MessageId::FooterWorkedChip).replace(
                    "{duration}",
                    &codewhale_command_contract::elapsed::format_elapsed_secs(worked.as_secs()),
                ),
                if turn.is_some() {
                    ink
                } else {
                    ChromeInk::MetadataValue
                },
            )
        });
    (turn_clock, session_clock)
}

/// The context reading and warning use the same snapshot.
pub(crate) fn context_percent_from_app(app: &App) -> u8 {
    crate::tui::ui::context_usage_snapshot(app)
        .map(|(_, _, percent)| percent.round().clamp(0.0, 100.0) as u8)
        .unwrap_or(0)
}

/// The live counts: running sub-agents, live shells, background tasks,
/// scheduled automation, and decisions waiting on you. Each count is
/// zero-suppressed — the bar never grows furniture for work that is not
/// happening.
fn live_counts(
    app: &App,
    tier: ShellTier,
) -> (
    Vec<(String, ChromeInk)>,
    Vec<crate::tui::tideline::InteractionAction>,
) {
    use crate::tui::background_indicator::{PendingItemKind, pending_work_from_app};
    use crate::tui::tideline::InteractionAction;
    use crate::tui::work_surface::RailPanel;
    let mut counts = Vec::new();
    let mut panels = Vec::new();
    if !crate::tui::work_surface::bar_visible(app) {
        let agents = crate::tui::subagent_routing::running_agent_count(app);
        match agents {
            0 => {}
            1 => {
                counts.push((
                    tr(app.ui_locale, MessageId::FooterAgentSingular).into_owned(),
                    ChromeInk::Active,
                ));
                panels.push(InteractionAction::ShowDockPanel(RailPanel::Agents));
            }
            n => {
                counts.push((
                    tr(app.ui_locale, MessageId::FooterAgentsPlural)
                        .replace("{count}", &n.to_string()),
                    ChromeInk::Active,
                ));
                panels.push(InteractionAction::ShowDockPanel(RailPanel::Agents));
            }
        }
        let shells = app
            .task_panel
            .iter()
            .filter(|entry| crate::tui::background_indicator::is_live_shell_entry(entry))
            .count();
        if shells > 0 {
            counts.push((
                format!("{shells} {}", PendingItemKind::Shell.plural_noun(shells)),
                ChromeInk::Active,
            ));
            panels.push(InteractionAction::ShowDockPanel(RailPanel::Background));
        }
        let tasks = pending_work_from_app(app).count(PendingItemKind::Task);
        if tasks > 0 {
            counts.push((
                format!("{tasks} {}", PendingItemKind::Task.plural_noun(tasks)),
                ChromeInk::Active,
            ));
            panels.push(InteractionAction::ShowDockPanel(RailPanel::Background));
        }
    }
    // Scheduled automation: the `AutomationPanelState` projection stays the
    // single owner; Compact keeps the abbreviated count (chrome sheds
    // before content) and the ink says whether a run failed unacknowledged.
    let automation = if tier == ShellTier::Compact {
        app.automation_panel.activity_slot_compact()
    } else {
        app.automation_panel.activity_slot(app.ui_locale)
    };
    if let Some(automation) = automation {
        counts.push((automation, app.automation_panel.activity_ink()));
        panels.push(InteractionAction::OpenAutomations);
    }
    let needs_you = crate::tui::agent_view::needs_you_count(app);
    if needs_you > 0 {
        counts.push((
            tr(app.ui_locale, MessageId::AgentViewNeedsYouCount)
                .replace("{count}", &needs_you.to_string()),
            ChromeInk::Attention,
        ));
    }
    (counts, panels)
}

fn interrupt_hint(app: &App, action: MessageId, foot: Option<u16>) -> String {
    let full = app.tr(action);
    let Some(width) = foot else {
        return full.into_owned();
    };
    let room = usize::from(width.saturating_sub(3));
    if full.width() <= room {
        return full.into_owned();
    }
    if action == MessageId::FooterHintSwitchModel && "Esc, /model".width() <= room {
        return "Esc, /model".to_owned();
    }
    let short = format!("Esc {}", app.tr(MessageId::SidebarStopControl));
    if short.width() <= room {
        short
    } else {
        "Esc".to_owned()
    }
}

/// Build the posture bar's facts from live `App` state. `width` is the
/// row's width — notices clause-shed against it, never dangle.
pub(crate) fn tideline_footer_from_app(app: &mut App, width: u16) -> TidelineFooterFacts {
    use crate::tui::shell_key_routing::{ShellBindingId, binding};
    let activity = LiveActivity::from_app(app);
    let phase = ShellPhase::from_app_with_activity(app, activity);
    let (_, phase_label) = phase_marker_with_activity(app, phase, activity);
    let model_wait = crate::tui::model_wait::elapsed(app)
        .filter(|_| phase == ShellPhase::Working && activity.kind() == LiveActivityKind::Working)
        .filter(|waited| *waited >= crate::tui::model_wait::SHOW_AFTER);
    let tier = ShellTier::for_chrome_width(width);
    let focus = app.focus();

    let (dial_text, dial_ink) = crate::tui::underwater::dial_chip(app);
    let in_cloud = app.cloud_thread.is_some();
    let permission_elsewhere = crate::tui::composer_chrome::permission_visible(app);
    let permission_chip = if permission_elsewhere {
        (String::new(), dial_ink)
    } else if let Some(thread) = &app.cloud_thread {
        (thread.header(app).1, ChromeInk::Metadata)
    } else {
        (dial_text.into_owned(), dial_ink)
    };
    let waiting_clock = model_wait
        .map(|waited| (tr(app.ui_locale, MessageId::PhaseWaitingForModel), waited))
        .filter(|(label, _)| {
            permission_chip.0.width() + label.width() + WAITING_CLOCK_SPARE <= usize::from(width)
        })
        .map(|(label, waited)| {
            format!(
                "{label} {}",
                codewhale_command_contract::elapsed::format_elapsed_secs(waited.as_secs())
            )
        });
    // Cycle keys come from the binding table and only when that binding is
    // live for the current focus.
    let live_chord = |id: ShellBindingId| -> Option<&'static str> {
        let binding = binding(id);
        binding.focus.admits(focus).then_some(binding.footer_chord)
    };

    // The one hint that applies now: the interrupt affordance while a turn is
    // running, else the arrow keys the empty composer lends to the agent
    // roster. Each hint retires once its binding has been used enough times
    // (`footer_hints::retired`): a taught binding renders the bare state,
    // never more chrome. A long wait for the model names the way out instead,
    // however well the interrupt key is known.
    let learned = |key| crate::tui::footer_hints::retired(&app.footer_hint_uses, key);
    let foot = (permission_elsewhere && app.shore.says_work()).then_some(width);
    let hint = if model_wait.is_some_and(|waited| waited >= crate::tui::model_wait::OFFER_AFTER)
        && crate::tui::composer_ui::esc_interrupts(app)
    {
        Some((
            interrupt_hint(app, MessageId::FooterHintSwitchModel, foot),
            ChromeInk::MetadataHint,
        ))
    } else if matches!(phase, ShellPhase::Working | ShellPhase::Verifying)
        && !learned(crate::tui::footer_hints::ESC_INTERRUPT)
        && crate::tui::composer_ui::esc_interrupts(app)
    {
        Some((
            interrupt_hint(app, MessageId::FooterHintEscInterrupt, foot),
            ChromeInk::MetadataHint,
        ))
    } else if !learned(crate::tui::footer_hints::AGENT_ARROWS)
        && crate::tui::agent_focus::shell_shortcuts_available(app, false)
    {
        Some((
            crate::tui::agent_focus::footer_agent_hints(app),
            ChromeInk::MetadataHint,
        ))
    } else {
        None
    };

    // The right slot: the live status toast if one is owed, else the compact
    // MCP or plugin boot chip, else the remote-control state when it is on.
    // Clause-shed against half the row — the posture facts own the other
    // half — and, while a turn runs, against what the turn clock leaves. In
    // the message box's foot only the counts share the row with it.
    let (counts, count_actions) = live_counts(app, tier);
    let beside_counts: usize = counts
        .iter()
        .map(|(words, _)| words.width() + ITEM_SEPARATOR_WIDTH)
        .sum();
    let row = usize::from(width);
    let notice_budget = if permission_elsewhere {
        row.saturating_sub(beside_counts + ITEM_SEPARATOR_WIDTH)
    } else {
        (row / 2)
            .max(8)
            .min(row.saturating_sub(permission_chip.0.width() + 5))
    };
    let (turn_clock, session_clock) = working_clock(app, phase, &phase_label);
    let wait = if matches!(phase, ShellPhase::Working | ShellPhase::Verifying)
        && !matches!(
            activity.kind(),
            LiveActivityKind::Compacting | LiveActivityKind::AutoCompacting
        ) {
        crate::tui::model_wait::shell_clock(
            app,
            usize::from(width).saturating_sub(permission_chip.0.width() + 8),
        )
    } else {
        None
    };
    let turn_clock = turn_clock.map(|(clock, ink)| (wait.or(waiting_clock).unwrap_or(clock), ink));
    let clock_stays = !(permission_elsewhere && app.shore.says_work());
    let beside_clock = turn_clock
        .as_ref()
        .filter(|_| clock_stays)
        .map(|(clock, _)| {
            usize::from(width).saturating_sub(permission_chip.0.width() + clock.width() + 8)
        });
    let beside_hint = beside_clock.zip(hint.as_ref()).map(|(budget, (hint, _))| {
        notice_budget.min(budget.saturating_sub(hint.width() + ITEM_SEPARATOR_WIDTH))
    });
    let notice_budget = beside_clock.map_or(notice_budget, |budget| notice_budget.min(budget));
    let right = selected_notice(app.active_status_toast(phase), &phase_label)
        .map(|(text, fallbacks, ink, urgent)| {
            (
                text,
                fallbacks,
                if ink == ChromeInk::Info {
                    ChromeInk::Metadata
                } else {
                    ink
                },
                urgent,
            )
        })
        .or_else(|| {
            // The launch screen carries the full MCP block — every state, with
            // the failing and unauthorized servers named. Repeating a squeezed
            // one-server chip down here would give the same fact two homes and
            // show strictly less of it. Suppress the chip, not the surface:
            // `SessionBootSurface::from_app` stays untouched so every other
            // consumer of boot state, including the launch block itself, is
            // unaffected.
            if app.launch.visible {
                return None;
            }
            let boot = crate::tui::session_boot::SessionBootSurface::from_app(app)
                .quiet_announced(&app.mcp_announced_problems);
            boot.activity_notice(notice_budget)
                .map(|chip| (chip.text, Vec::new(), boot_activity_ink(chip.level), false))
        })
        .and_then(|(text, fallbacks, ink, urgent)| {
            beside_hint
                .and_then(|budget| {
                    std::iter::once(&text)
                        .chain(&fallbacks)
                        .map(|candidate| candidate.trim())
                        .find(|candidate| !candidate.is_empty() && candidate.width() <= budget)
                        .map(str::to_string)
                })
                .or_else(|| fit_notice_candidates(&text, &fallbacks, notice_budget, urgent))
                .map(|fitted| (fitted, ink))
        })
        .or_else(|| {
            if app.remote_control.status() == codewhale_app_server::remote_control::Status::Failed {
                let notice = format!("/rc status · {}", tr(app.ui_locale, MessageId::PhaseFailed));
                fit_notice(&notice, notice_budget, false)
                    .or_else(|| fit_notice("/rc status", notice_budget, false))
                    .map(|text| (text, ChromeInk::Failure))
            } else {
                app.remote_control
                    .status_word()
                    .map(|word| (format!("/rc {word}"), ChromeInk::Info))
            }
        });

    TidelineFooterFacts {
        permission_chip,
        permission_key: live_chord(ShellBindingId::PermissionCycle)
            .filter(|_| !in_cloud && !permission_elsewhere)
            .map(|chord| {
                let learned = !matches!(
                    app.approval_mode,
                    codewhale_execpolicy::ApprovalMode::Auto
                        | codewhale_execpolicy::ApprovalMode::Bypass
                ) && crate::tui::footer_hints::retired(
                    &app.footer_hint_uses,
                    crate::tui::footer_hints::PERMISSION_CYCLE,
                );
                if learned || turn_clock.is_some() {
                    chord.to_string()
                } else {
                    tr(app.ui_locale, MessageId::FooterPermissionKeyHint).replace("{key}", chord)
                }
            }),
        turn_clock,
        counts,
        session_clock,
        count_actions,
        hint,
        context_percent: context_percent_from_app(app),
        right,
        locale: app.ui_locale,
    }
}

#[cfg(test)]
mod tideline_tests;

#[cfg(test)]
mod posture_tests;
