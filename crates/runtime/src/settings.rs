//! Settings system - Persistent user preferences
//!
//! Settings are stored at ~/.codewhale/settings.toml, with a platform
//! config-dir fallback that is migrated on load.
//!
//! There is one persisted settings store. The historical `tui.toml` second
//! store is folded into it on load and moved aside with a receipt — see
//! [`TuiPrefsMigration`].

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use codewhale_config::resolve::Layer;
use codewhale_localization::normalize_configured_locale;
use codewhale_palette::{normalize_hex_rgb_color, normalize_theme_setting};

const SETTINGS_FILE_NAME: &str = "settings.toml";
static LAUNCH_CONFIG: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Fresh terminal installs and explicit theme resets share one default.
use codewhale_config::settings_schema::DEFAULT_TUI_THEME;

/// Smallest Top work surface that can show its divider plus the compact
/// goal / to-do / Agent projection without turning the rail into invisible
/// keyboard state. Older releases accepted two rows, which left only one
/// content row and could hide every actionable item behind the goal title.
pub const WORK_SURFACE_TOP_HEIGHT_MIN: u16 = 5;
pub const WORK_SURFACE_TOP_HEIGHT_MAX: u16 = 40;
pub const WORK_SURFACE_SIDE_WIDTH_MIN: u16 = 26;
pub const WORK_SURFACE_SIDE_WIDTH_MAX: u16 = 120;
pub(crate) const THINKING_PREVIEW_LINES_MAX: usize = 40;
pub(crate) const COMPACT_THRESHOLD_MIN: u8 = 10;
pub(crate) const COMPACT_THRESHOLD_MAX: u8 = 100;
const TUI_PREFS_FILE_NAME: &str = "tui.toml";

/// How successful structured file mutations are represented in the live
/// transcript. Exact evidence is retained for inspection in every mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum InlineDiffMode {
    /// Show a bounded red/green unified diff plus semantic change statistics.
    #[default]
    Full,
    /// Show only bounded semantic change statistics.
    Summary,
    /// Keep the calm File outcome row without any inline diff detail.
    Off,
}

impl InlineDiffMode {
    #[must_use]
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "summary" => Self::Summary,
            "off" => Self::Off,
            _ => Self::Full,
        }
    }

    #[must_use]
    pub const fn as_setting(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Summary => "summary",
            Self::Off => "off",
        }
    }
}

// ============================================================================
// tui.toml — folded into settings.toml (0.9.12: one settings store)
// ============================================================================

/// What the one-time `tui.toml` fold did, so a session can say it out loud.
///
/// `tui.toml` used to be a second persisted store for `theme`, `font_size`,
/// and keybind overrides. Startup never read it, so a theme saved there could
/// disagree with `settings.toml` forever and nothing told the user which store
/// won. The file is now folded into `settings.toml` at load: a value
/// `settings.toml` does not already own explicitly is adopted, a value it does
/// own is reported as kept, and a key with no `Settings` field is quarantined
/// by name. The original bytes are moved to a dated backup — never deleted,
/// never silently dropped.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TuiPrefsMigration {
    /// The `tui.toml` that was folded.
    pub source: PathBuf,
    /// Where its original bytes now live.
    pub backup: Option<PathBuf>,
    /// `(settings key, adopted value)` folded into `settings.toml`.
    pub folded: Vec<(String, String)>,
    /// `(settings key, tui.toml value, settings.toml value)` — settings.toml
    /// already owned the key explicitly, so it won.
    pub kept: Vec<(String, String, String)>,
    /// `tui.toml` keys with no home in [`Settings`]. Listed, never dropped.
    pub quarantined: Vec<String>,
}

impl TuiPrefsMigration {
    /// Whether anything at all is worth telling the user about.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.folded.is_empty() && self.kept.is_empty() && self.quarantined.is_empty()
    }

    /// One localized line per outcome, in the order a reader needs them:
    /// what moved, what did not, and what was parked.
    #[must_use]
    pub fn lines(&self, locale: codewhale_localization::Locale) -> Vec<String> {
        use codewhale_localization::{MessageId, tr};

        let backup = self
            .backup
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| self.source.display().to_string());
        let mut lines = Vec::new();
        for (key, value) in &self.folded {
            lines.push(
                tr(locale, MessageId::SettingsTuiPrefsFolded)
                    .replace("{key}", key)
                    .replace("{value}", value),
            );
        }
        for (key, from_prefs, from_settings) in &self.kept {
            lines.push(
                tr(locale, MessageId::SettingsTuiPrefsKept)
                    .replace("{key}", key)
                    .replace("{prefs}", from_prefs)
                    .replace("{settings}", from_settings),
            );
        }
        if !self.quarantined.is_empty() {
            lines.push(
                tr(locale, MessageId::SettingsTuiPrefsQuarantined)
                    .replace("{keys}", &self.quarantined.join(", "))
                    .replace("{path}", &backup),
            );
        }
        lines
    }
}

/// The `tui.toml` next to each settings candidate, first existing wins.
fn tui_prefs_path_from_settings_candidates(
    primary: Option<&Path>,
    legacy_home: Option<&Path>,
) -> Option<PathBuf> {
    [primary, legacy_home]
        .into_iter()
        .flatten()
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name == SETTINGS_FILE_NAME)
        })
        .map(|path| path.with_file_name(TUI_PREFS_FILE_NAME))
        .find(|path| path.exists())
}

/// Move `path` aside to `tui.toml.migrated-<YYYYMMDD>`, never clobbering an
/// existing backup. The bytes are preserved; only the name changes, so the
/// dead store cannot reappear as a second source of truth on the next launch.
fn back_up_tui_prefs(path: &Path) -> Result<PathBuf> {
    let stamp = chrono::Local::now().format("%Y%m%d").to_string();
    let base = format!("{TUI_PREFS_FILE_NAME}.migrated-{stamp}");
    let mut candidate = path.with_file_name(&base);
    let mut attempt = 1u32;
    while candidate.exists() {
        candidate = path.with_file_name(format!("{base}-{attempt}"));
        attempt += 1;
    }
    std::fs::rename(path, &candidate)
        .with_context(|| format!("Failed to move {} aside", path.display()))?;
    Ok(candidate)
}

/// Fold a legacy `tui.toml` into `settings`, returning the receipt.
///
/// `explicit` reports whether `settings.toml` named a key itself; an explicit
/// value always wins, and the disagreement is recorded rather than resolved
/// behind the user's back. When `apply` is false (read-only diagnostics) the
/// values are still folded in memory but no file is moved or written.
fn fold_tui_prefs(
    settings: &mut Settings,
    explicit: &std::collections::BTreeSet<String>,
    prefs_path: &Path,
    apply: bool,
) -> Option<TuiPrefsMigration> {
    let raw = std::fs::read_to_string(prefs_path).ok()?;
    let mut receipt = TuiPrefsMigration {
        source: prefs_path.to_path_buf(),
        ..TuiPrefsMigration::default()
    };
    match toml::from_str::<toml::Value>(&raw) {
        Ok(toml::Value::Table(table)) => {
            for (key, value) in table {
                // `theme` is the only tui.toml key with a `Settings` field.
                // `font_size` and `[keybinds]` never had one, so they are
                // quarantined by name instead of being thrown away.
                if key != "theme" {
                    receipt.quarantined.push(key);
                    continue;
                }
                let Some(theme) = value.as_str().map(str::to_string) else {
                    receipt.quarantined.push(key);
                    continue;
                };
                let normalized = normalize_settings_theme(&theme);
                if explicit.contains("theme") {
                    if normalized != settings.theme {
                        receipt.kept.push((key, normalized, settings.theme.clone()));
                    }
                } else {
                    settings.theme = normalized.clone();
                    receipt.folded.push((key, normalized));
                }
            }
        }
        _ => {
            // Unreadable bytes are still the user's: park the whole file
            // under its own name rather than guessing at its contents.
            receipt.quarantined.push(TUI_PREFS_FILE_NAME.to_string());
        }
    }
    receipt.quarantined.sort();

    if apply {
        match back_up_tui_prefs(prefs_path) {
            Ok(backup) => receipt.backup = Some(backup),
            Err(error) => {
                tracing::warn!("failed to move {} aside: {error:#}", prefs_path.display());
            }
        }
    }
    Some(receipt)
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChromeDensity {
    #[default]
    Comfortable,
    Quiet,
}

impl ChromeDensity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Comfortable => "comfortable",
            Self::Quiet => "quiet",
        }
    }
}

/// User settings with defaults
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PinnedModel {
    /// Exact configured provider identity; labels never replace this value.
    pub provider: String,
    /// Exact provider-owned model id.
    pub model: String,
    /// Optional presentation-only label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Auto-compact conversations when they approach the model limit.
    pub auto_compact: bool,
    /// Context-window percentage that triggers pre-send auto-compaction when
    /// `auto_compact` is enabled. The hard token floor still applies.
    pub auto_compact_threshold_percent: f64,
    /// Whether the persisted settings file expressed an auto-compaction
    /// preference. Runtime defaults must not be written back as user intent
    /// when an unrelated setting is saved.
    #[serde(skip)]
    pub auto_compact_explicit: bool,
    /// Reduce status noise and collapse details more aggressively
    pub calm_mode: bool,
    /// Use the pet as the main view on the next launch.
    pub pet_mode: bool,
    /// Dense tool-run collapse mode: compact, expanded, or calm.
    pub tool_collapse_mode: String,
    /// Reduce decorative motion. This must never synthesize model text speed;
    /// streaming follows upstream deltas in both modes.
    pub low_motion: bool,
    /// Set when the persisted file existed but could not be parsed and the
    /// values above are defaults. Never serialized; surfaces must not present
    /// these defaults as saved.
    #[serde(skip)]
    pub load_error: Option<String>,
    /// Enable expressive live-state motion. This affects chrome and state
    /// affordances only; model text always follows upstream stream deltas.
    pub fancy_animations: bool,
    /// Focus-context texture prototype for modal views (#4823): `off`
    /// (default), `scrim` dims the area outside the focused modal, `grain`
    /// sprinkles deterministic dots over blank cells there. Static texture,
    /// never obscures text; unknown values fall back to `off` at render time.
    pub focus_texture: String,
    /// Workbar edge (top by default), or off.
    pub work_surface_placement: String,
    pub work_surface_compact: bool,
    /// Remembered total height (content plus divider) for top Work placement.
    pub work_surface_top_height: u16,
    /// Remembered total width (content plus divider) for side Work placement.
    pub work_surface_side_width: u16,
    /// Which panel the rail shows: tasks, agents, context, or pinned.
    /// Orthogonal to `work_surface_placement` (rail unification, 0.9.4).
    pub rail_panel: String,
    /// Runtime-only: whether the loaded settings document explicitly named
    /// `rail_panel`. The sidebar→rail migration must not override an
    /// explicit choice that happens to equal the default ("tasks").
    #[serde(skip)]
    pub(crate) rail_panel_explicit: bool,
    /// Runtime-only: whether the loaded settings document explicitly named
    /// `work_surface_placement`. A legacy hidden sidebar must become `off`,
    /// unless the user had already chosen a first-class rail placement.
    #[serde(skip)]
    pub(crate) work_surface_placement_explicit: bool,
    /// Runtime-only 30 FPS cap for terminals that flicker at high redraw
    /// rates. Separate from accessibility motion and text delivery.
    #[serde(skip)]
    pub constrained_frame_rate: bool,
    /// Enable terminal bracketed-paste mode. Default true. Disable if your
    /// terminal mishandles the `\e[?2004h` escape (rare; some legacy
    /// terminals over SSH+screen multiplex without the cap).
    pub bracketed_paste: bool,
    /// Enable rapid-key paste-burst detection for terminals that do not emit
    /// bracketed-paste events. Independent from `bracketed_paste`.
    pub paste_burst_detection: bool,
    /// Maximum number of file-mention popup candidates retained before the
    /// composer renders its visible window. The widget paginates by terminal
    /// height, so this is a data-side cap rather than a visible-row budget.
    pub mention_menu_limit: usize,
    /// Maximum workspace depth for `@`-mention completion walks. `0` means
    /// unlimited depth; use with care in very large repositories.
    pub mention_walk_depth: usize,
    /// `@`-mention completion behavior: fuzzy workspace search or deterministic
    /// directory browser.
    pub mention_menu_behavior: String,
    /// Show thinking blocks from the model
    pub show_thinking: bool,
    /// When true, thinking blocks render expanded by default instead of
    /// collapsed. Space still toggles collapse/expand. Useful for SSH/tmux
    /// users where the Space key may be captured by the terminal layer.
    #[serde(default)]
    pub thinking_default_expanded: bool,
    /// Collapsed completed-thought preview rows. Default 2 (compact).
    /// Set `10` for the older dump, or `0` for header-only. Full expand is
    /// still `thinking_default_expanded` / Space.
    #[serde(default = "default_thinking_preview_lines")]
    pub thinking_preview_lines: usize,
    /// Keep thinking visible while disabling its filled background treatment.
    pub thinking_highlight: bool,
    /// When true, Help/shortcuts groups start expanded. Default false folds
    /// the long tail. Type-to-filter still unfolds matches.
    #[serde(default)]
    pub help_expand_groups: bool,
    /// Show quiet, action-triggered command discovery tips.
    #[serde(default = "default_true")]
    pub contextual_tips: bool,
    /// Pin the last user prompt at the top of the transcript when it has
    /// scrolled off. Default on.
    #[serde(default = "default_true")]
    pub pin_last_prompt: bool,
    /// Show detailed tool output
    pub show_tool_details: bool,
    /// Successful structured File mutation evidence: full, summary, or off.
    /// This affects inline presentation only; exact evidence remains available
    /// through the tool-details route in every mode.
    pub inline_diffs: String,
    pub inline_diff_external_paths: bool,
    /// UI locale: auto, en, ja, zh-Hans, zh-Hant, pt-BR, es-419, vi, ko,
    /// ca, de, fr, id, hi, ru, uk.
    /// Every shipped pack holds full `en.json` parity; nothing falls back.
    pub locale: String,
    /// Named UI theme. `"underwater"` is the fresh-install default: a dark
    /// navy water column. `"shoreline"` is the warm charcoal alternative.
    /// `"terminal"` fully inherits the
    /// host terminal's foreground/background. `"system"`, `"dark"`,
    /// `"light"`, `"grayscale"`, and the community presets:
    /// `"catppuccin-mocha"`, `"tokyo-night"`, `"dracula"`,
    /// `"gruvbox-dark"`. The `background_color` setting still overrides the
    /// surface color on top of the resolved theme.
    pub theme: String,
    /// Optional main TUI background color as a 6-digit hex RGB value.
    pub background_color: Option<String>,
    pub chrome_density: ChromeDensity,
    /// Composer layout density: compact, comfortable, spacious
    pub composer_density: String,
    /// Show a border around the composer input area
    pub composer_border: bool,
    /// Keep bare Enter available for multiline drafting. When enabled,
    /// Alt+Enter and supported Shift+Enter submit; Ctrl+J remains a newline shortcut.
    #[serde(default)]
    pub composer_multiline_mode: bool,
    #[serde(default = "default_history_suggestions")]
    pub history_suggestions: bool,
    /// Composer editing mode: "normal" (default) or "vim" for modal editing.
    /// When set to "vim" the composer starts in Normal mode; press i/a/o to
    /// enter Insert mode and Esc to return to Normal.
    pub composer_vim_mode: String,
    /// Transcript spacing rhythm: compact, comfortable, spacious
    pub transcript_spacing: String,
    /// Default mode: "agent" (Work) or "plan". Legacy permission
    /// shorthands are accepted for migration but never advertised as modes.
    pub default_mode: String,
    /// Legacy sidebar width as percentage of terminal width. Load-only
    /// migration shim (0.9.4 rail unification): read by
    /// `migrate_sidebar_settings_to_rail`, never written back.
    #[serde(skip_serializing)]
    pub sidebar_width_percent: u16,
    /// Legacy sidebar focus mode: pinned, auto, tasks, agents, context,
    /// hidden. Load-only migration shim, never written back.
    #[serde(skip_serializing)]
    pub sidebar_focus: String,
    /// Enable the session-context panel (#504). Shows working set, tokens,
    /// cost, MCP/LSP status, cycle count, and memory info.
    pub context_panel: bool,
    /// Show the persistent Sessions rail in the sidebar (#2934).
    ///
    /// Off by default: the rail spends sidebar rows that Work, Activity, and
    /// Agents already compete for, so it is opt-in rather than something a
    /// user discovers by having their layout change under them.
    #[serde(default, skip_serializing_if = "is_false")]
    pub sessions_rail: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub agent_view_on_start: bool,
    /// Reattach to this workspace's most recent session on startup (#2934).
    ///
    /// Off by default. `--resume`/`--continue` remain the explicit paths and
    /// always take precedence; when this is on, startup still refuses to
    /// resume an archived, unreadable, or foreign-workspace session and falls
    /// back to a fresh transcript with a receipt. See
    /// `crate::session_resume` for the decision table.
    #[serde(default, skip_serializing_if = "is_false")]
    pub session_auto_resume: bool,
    pub archive_idle: String,
    /// Cost display currency: usd or cny.
    pub cost_currency: String,
    /// Maximum number of input history entries to save
    pub max_input_history: usize,
    /// Archived startup provider used only to migrate older settings into config.
    pub default_provider: Option<String>,
    /// Archived DeepSeek fallback used only by the config selection migration.
    pub default_model: Option<String>,
    /// Default reasoning effort selected from the TUI model picker.
    /// `None` falls back to `config.toml` and then the runtime default.
    pub reasoning_effort: Option<String>,
    /// TUI-only Shift+Tab posture: ask, auto-review, or full-access.
    /// An explicit/managed `config.toml` approval policy always takes
    /// precedence, so this preference cannot loosen project requirements.
    /// This is **tool-approval posture**, not filesystem scope — see
    /// [`Self::sandbox_mode`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_posture: Option<String>,
    /// Filesystem sandbox scope, independent of approval posture:
    /// `read-only | workspace-write | danger-full-access | external-sandbox`.
    /// Surfaced in Settings and the shell so "Full Access" (approval) is
    /// never confused with unrestricted filesystem writes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub whale_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub whale_color: Option<String>,
    /// Archived provider model choices used only by the config selection
    /// migration. Preserve them on unrelated settings saves until migrated.
    pub provider_models: Option<std::collections::HashMap<String, String>>,
    /// Legacy additive picker list written by older builds on every model
    /// switch. Nothing reads it any more (#6533): the picker ranks by recent
    /// use instead. Parsed and preserved only so old files load and survive
    /// unrelated saves until a cleanup removes the table.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled_models: Option<std::collections::HashMap<String, Vec<String>>>,
    /// Exact provider/model tuples pinned to the top of model choosers, in
    /// user-defined order. Stale entries remain persisted and visible.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pinned_models: Vec<PinnedModel>,
    /// Header status indicator next to the effort chip. Cycles through a
    /// per-turn animation keyed off `App::turn_started_at`:
    /// - `"cw"` (default): static typographic Codewhale mark.
    /// - `"whale"`: historical `🐳 → 🐋` 12-frame sequence
    ///   originally shipped in v0.3.5, removed in v0.8.x's "smoother TUI
    ///   streaming" pass, restored in v0.8.30. Idle frame is a steady `🐳`.
    /// - `"dots"`: the 6-frame geometric sequence (`◍ ◉ ◌ ◌ ◉ ◍`) that
    ///   replaced the whale during the dots era.
    /// - `"off"`: hide the indicator entirely.
    pub status_indicator: String,
    /// Whether to wrap each draw in DEC mode 2026 synchronized output
    /// (`\x1b[?2026h` … `\x1b[?2026l`). Synchronized output asks the
    /// terminal to defer rendering until the whole frame is staged so
    /// GPU-accelerated terminals (Ghostty, VS Code, Kitty, WezTerm)
    /// don't flash a blank intermediate frame.
    ///
    /// - `"auto"` (default): emit DEC 2026 unless an environment signal
    ///   says the active terminal mishandles it (currently Ptyxis 50.x
    ///   on VTE 0.84.x — see [`Settings::apply_env_overrides`]).
    /// - `"on"`: always emit DEC 2026 (override the auto opt-out).
    /// - `"off"`: never emit DEC 2026. Use this if your terminal flashes
    ///   the whole screen on every redraw — most often Ptyxis on
    ///   Ubuntu 26.04 today; historically also some legacy ssh+screen
    ///   stacks. The cost of `off` is brief tearing on terminals that
    ///   *do* support DEC 2026; it is purely a rendering-quality knob,
    ///   not a correctness one.
    pub synchronized_output: String,
    /// Follow symbolic links during workspace file discovery walks (`@`-mention
    /// completion, fuzzy resolve, and the file-index builder). When `false`
    /// (default) symlinked directories are skipped, which keeps walks fast and
    /// avoids accidentally traversing into system paths. Set to `true` to
    /// support symlink-based multi-project workspaces where several project
    /// directories are symlinked into a single hub directory.
    ///
    /// **Note**: The walker has built-in cycle detection that skips already-
    /// visited real paths, so symlink loops (A→B→A) will not cause infinite
    /// recursion. However, enabling this on workspaces with symlinks that
    /// point to large directory trees (e.g. `/usr`, home directories) can
    /// significantly increase first-turn latency and memory usage.
    pub workspace_follow_symlinks: bool,
    /// One-time Fleet + Hotbar introduction has been shown. Drives a single
    /// launch nudge (see `App::maybe_show_feature_intro`) so returning users
    /// see it exactly once and never on subsequent launches.
    pub feature_intro_shown: bool,
    /// One-time YOLO deprecation toast has been shown. Suppresses the repeat
    /// toast after the first sighting per install (persisted across sessions).
    pub yolo_deprecation_shown: bool,
    /// One-time Operate-retirement toast has been shown. Same suppression
    /// contract as `yolo_deprecation_shown`.
    pub operate_deprecation_shown: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_preferences_notice_shown: Option<String>,
    #[serde(default)]
    pub work_surface_bottom_migrated: bool,
    #[serde(default)]
    pub work_surface_top_migrated: bool,
    /// Plugin names explicitly dismissed from proactive suggestions. Manual
    /// plugin commands remain available. Names are stored in lowercase.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub dismissed_plugin_suggestions: std::collections::BTreeSet<String>,
    /// Persisted use counts for the Tideline footer key hints. Keys are the
    /// stable hint identifiers in `crate::tui::footer_hints`; a hint retires
    /// to its bare state once its binding has been used enough times.
    /// Omitted entirely before the first recorded use.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub footer_hint_uses: std::collections::BTreeMap<String, u8>,
    #[serde(default, skip_serializing_if = "AgentSettings::is_empty")]
    pub agents: AgentSettings,
    /// True only for the current load when `default_mode = "yolo"` was read
    /// from an older settings file. App startup uses this provenance to migrate
    /// the old bundled Full Access choice without weakening project or managed
    /// approval policy. It is never written back to disk.
    #[serde(skip)]
    pub legacy_yolo_default: bool,
    /// True only for the current load when a retired `default_mode =
    /// "operate"` spelling was read. Never written back to disk.
    #[serde(skip)]
    pub legacy_operate_default: bool,
    /// Receipt for the one-time `tui.toml` fold performed by this load.
    /// Never serialized: it describes what happened to a file, not a setting.
    #[serde(skip)]
    pub tui_prefs_migration: Option<TuiPrefsMigration>,
    /// Which layer supplied the in-force value of each schema key: user
    /// config for keys `settings.toml` named at load, the default for the
    /// rest, session for keys `set()` touched since. Runtime only — the
    /// resolver reads it, disk never sees it. CLI flags (2D) and managed
    /// policy / project producers mark their own layers when they land.
    #[serde(skip)]
    pub provenance: std::collections::BTreeMap<String, Layer>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentSettings {
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub quota: std::collections::BTreeMap<String, AgentQuotaSetting>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentQuotaSetting {
    #[serde(skip_serializing_if = "is_false")]
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub consented_at: Option<String>,
}

pub const AGENT_QUOTA_KEY_PREFIX: &str = "agents.quota.";
const MAX_AGENT_ID_CHARS: usize = 64;
const MAX_AGENT_QUOTA_ENTRIES: usize = 32;

impl AgentSettings {
    pub fn is_empty(&self) -> bool {
        self.quota.is_empty()
    }

    pub fn quota(&self, agent_id: &str) -> AgentQuotaSetting {
        self.quota.get(agent_id).cloned().unwrap_or_default()
    }

    fn set_quota_key(&mut self, key: &str, value: &str) -> Result<()> {
        let rest = &key[AGENT_QUOTA_KEY_PREFIX.len()..];
        let (agent_id, consent) = match rest.strip_suffix(".consent") {
            Some(agent_id) => (agent_id, true),
            None => (rest, false),
        };
        let valid_id = !agent_id.is_empty()
            && agent_id.len() <= MAX_AGENT_ID_CHARS
            && agent_id
                .chars()
                .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-');
        if !valid_id {
            anyhow::bail!(
                "Failed to update setting: `{key}` does not name an agent. Expected agents.quota.<agent> or agents.quota.<agent>.consent with a lowercase agent id."
            );
        }
        if !self.quota.contains_key(agent_id) && self.quota.len() >= MAX_AGENT_QUOTA_ENTRIES {
            anyhow::bail!(
                "Failed to update setting: `{key}` would exceed {MAX_AGENT_QUOTA_ENTRIES} agent quota entries. Turn one off first."
            );
        }
        let mut entry = self.quota(agent_id);
        if consent {
            entry.consented_at = match value.trim().to_ascii_lowercase().as_str() {
                "granted" => Some(chrono::Utc::now().to_rfc3339()),
                "revoked" => None,
                _ => anyhow::bail!(
                    "Failed to update setting: invalid consent for {key}. Expected: granted or revoked."
                ),
            };
        } else {
            entry.enabled = parse_bool(value).map_err(|_| {
                anyhow::anyhow!(
                    "Failed to update setting: invalid value for {key}. Expected: on or off."
                )
            })?;
        }
        if entry == AgentQuotaSetting::default() {
            self.quota.remove(agent_id);
        } else {
            self.quota.insert(agent_id.to_string(), entry);
        }
        Ok(())
    }
}

const fn default_history_suggestions() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            // Keep the persisted fallback `false`; startup code enables
            // auto-compaction by known model window when the user has not saved
            // an explicit preference. This preserves an explicit opt-out while
            // making long-session continuity the default runtime behavior.
            auto_compact: false,
            auto_compact_threshold_percent: 80.0,
            auto_compact_explicit: false,
            // #4095: default presentation is compact/calm; verbose detail is opt-in.
            calm_mode: true,
            pet_mode: false,
            tool_collapse_mode: "compact".to_string(),
            low_motion: false,
            load_error: None,
            fancy_animations: true,
            focus_texture: "off".to_string(),

            // Round 3 (2026-09-01): the bar's information lives under the
            // composer. Side rails are opt-in and fall back to the top strip
            // on narrow terminals.
            work_surface_placement: "top".to_string(),
            work_surface_compact: true,
            // Cap, not fixed height: the top strip auto-fits its rows and
            // only grows to this many lines (user request, 2026-07-23).
            work_surface_top_height: 8,
            work_surface_side_width: 30,
            rail_panel: "tasks".to_string(),
            rail_panel_explicit: false,
            work_surface_placement_explicit: false,
            constrained_frame_rate: false,
            bracketed_paste: true,
            paste_burst_detection: true,
            mention_menu_limit: 128,
            mention_walk_depth: 10,
            mention_menu_behavior: "fuzzy".to_string(),
            show_thinking: true,
            thinking_default_expanded: false,
            thinking_preview_lines: default_thinking_preview_lines(),
            thinking_highlight: true,
            help_expand_groups: false,
            contextual_tips: true,
            pin_last_prompt: true,
            show_tool_details: false,
            inline_diffs: "full".to_string(),
            inline_diff_external_paths: false,
            locale: "auto".to_string(),
            theme: DEFAULT_TUI_THEME.to_string(),
            background_color: None,
            chrome_density: ChromeDensity::default(),
            composer_density: "comfortable".to_string(),
            composer_border: true,
            composer_multiline_mode: false,
            history_suggestions: default_history_suggestions(),
            composer_vim_mode: "normal".to_string(),
            transcript_spacing: "spacious".to_string(),
            default_mode: "agent".to_string(),
            sidebar_width_percent: 28,
            sidebar_focus: "auto".to_string(),
            context_panel: false,
            sessions_rail: false,
            agent_view_on_start: false,
            session_auto_resume: false,
            archive_idle: "never".to_owned(),
            cost_currency: "usd".to_string(),
            max_input_history: 100,
            default_provider: None,
            default_model: None,
            reasoning_effort: None,
            permission_posture: None,
            whale_name: None,
            whale_color: None,
            sandbox_mode: None,
            provider_models: None,
            enabled_models: None,
            pinned_models: Vec::new(),
            // The whale lives in the terminal window title (OSC 0). The in-app
            // header defaults to the static typographic `cw` mark so the two
            // surfaces do not compete with a second spinner.
            status_indicator: "cw".to_string(),
            synchronized_output: "auto".to_string(),
            workspace_follow_symlinks: false,
            feature_intro_shown: false,
            yolo_deprecation_shown: false,
            operate_deprecation_shown: false,
            account_preferences_notice_shown: None,
            legacy_operate_default: false,
            work_surface_bottom_migrated: false,
            work_surface_top_migrated: false,
            dismissed_plugin_suggestions: std::collections::BTreeSet::new(),
            footer_hint_uses: std::collections::BTreeMap::new(),
            agents: AgentSettings::default(),
            legacy_yolo_default: false,
            tui_prefs_migration: None,
            provenance: std::collections::BTreeMap::new(),
        }
    }
}

/// The `calm` transcript preset (#3478): a coherent "beautiful/calm" bundle that
/// favors a quiet, readable transcript over debug-dense output. Presentation
/// only, and evidence-preserving — `show_thinking` is deliberately left untouched
/// (thinking stays visible) and tool runs only have their inline detail
/// collapsed, never hidden. Keyed by [`Settings::set`] names so the preset and a
/// single-key `/config` set share one validation path.
pub const CALM_PRESET_FIELDS: &[(&str, &str)] = &[
    ("calm_mode", "true"),
    ("tool_collapse", "calm"),
    ("transcript_spacing", "compact"),
    ("low_motion", "true"),
    ("fancy_animations", "false"),
    ("show_tool_details", "false"),
];

fn normalize_work_surface_placement(value: &str) -> &'static str {
    match value.trim().to_ascii_lowercase().as_str() {
        "top" => "top",
        "bottom" => "bottom",
        "left" => "left",
        "right" => "right",
        "off" => "off",
        _ => "top",
    }
}

fn normalize_rail_panel(value: &str) -> &'static str {
    match value.trim().to_ascii_lowercase().as_str() {
        "agents" => "agents",
        "background" => "background",
        "terminal" => "terminal",
        "files" => "files",
        "notepad" => "notepad",
        "context" => "context",
        "git" => "git",
        "price" => "price",
        "watch" => "watch",
        // `pinned` folded into the tasks view (2026-09-02 dock views).
        _ => "tasks",
    }
}

/// Rail unification (0.9.4): carry the classic sidebar's settings forward
/// instead of stranding them. `sidebar_focus` picks the rail panel —
/// pinned/tasks/agents/context map onto the same-named panels, auto folds
/// into the auto-fitting Tasks panel (it is the shipped default for
/// `sidebar_focus`, and "show work when there is work" is what Tasks does;
/// folding it into the always-on Pinned strip inverted that intent for every
/// upgrading user), and hidden turns the rail off.
/// `sidebar_width_percent` maps onto the absolute side width at a
/// 120-column reference. Auto-collapse itself is deliberately dropped: the
/// rail hides via placement off. Explicit new keys win over migrated ones.
fn migrate_sidebar_settings_to_rail(s: &mut Settings) {
    match s.sidebar_focus.trim().to_ascii_lowercase().as_str() {
        "hidden" | "hide" | "closed" | "off" | "none" => {
            // A legacy hidden sidebar is an explicit intent. Preserve it even
            // now that fresh sessions prefer the responsive left rail, but do
            // not override a newer placement the user explicitly saved.
            if !s.work_surface_placement_explicit {
                s.work_surface_placement = "off".to_string();
            }
        }
        // #5141 let users pin a dedicated sessions panel in the classic
        // sidebar; on the unified rail the equivalent surface is the
        // first-class sessions rail, so carry the intent forward by
        // enabling it.
        "sessions" | "sessions_rail" | "session_history" => {
            s.sessions_rail = true;
        }
        panel @ ("pinned" | "work" | "plan" | "todos" | "tasks" | "activity" | "live"
        | "running" | "agents" | "subagents" | "sub-agents" | "context" | "session"
        // `rail_panel == "tasks"` is the default, so only treat it as unset
        // when the document did not name the key explicitly. Failing the
        // guard falls through to the no-op arm below, which is exactly what
        // the old nested `if` did.
        | "auto")
            if s.rail_panel == "tasks" && !s.rail_panel_explicit =>
        {
            s.rail_panel = match panel {
                // `auto` is the shipped *default* for `sidebar_focus`, so
                // this arm runs for anyone who has a settings.toml at all
                // — even one that only sets `theme`. Auto-collapse meant
                // "show work when there is work", which is exactly the
                // Tasks panel (it auto-fits, and an empty projection
                // reserves no rows). Folding it into the always-on Pinned
                // strip inverted the intent and made a 4-row band the
                // effective default for every upgrading user.
                "tasks" | "activity" | "live" | "running" | "auto" => "tasks",
                "agents" | "subagents" | "sub-agents" => "agents",
                "context" | "session" => "context",
                _ => "pinned",
            }
            .to_string();
        }
        _ => {}
    }
    if s.sidebar_width_percent != 28 {
        let cols = (u32::from(s.sidebar_width_percent) * 120 / 100) as u16;
        s.work_surface_side_width =
            cols.clamp(WORK_SURFACE_SIDE_WIDTH_MIN, WORK_SURFACE_SIDE_WIDTH_MAX);
    }
}

fn normalize_inline_diffs(value: &str) -> &'static str {
    InlineDiffMode::parse(value).as_setting()
}

/// The `(key, value)` fields a named preset applies, or `None` for an unknown
/// name. Single source of truth shared by [`Settings::apply_preset`] and the
/// `/config preset` command so the bundle is never defined twice.
#[must_use]
pub fn preset_fields(name: &str) -> Option<&'static [(&'static str, &'static str)]> {
    match name.trim().to_ascii_lowercase().as_str() {
        "calm" => Some(CALM_PRESET_FIELDS),
        _ => None,
    }
}

enum ObservedOverride<'a> {
    Value(Option<&'a str>),
    DefaultMode(&'a str),
}

impl Settings {
    /// Get the canonical settings file path.
    ///
    /// Writes and reads target `~/.codewhale/settings.toml`. A platform
    /// config-dir `deepseek/settings.toml` copy from older installs remains
    /// readable and is migrated on first load; the legacy `~/.deepseek` root
    /// is migrated by the shared startup migration instead.
    pub fn path() -> Result<PathBuf> {
        let (primary, _legacy_home, legacy_config_dir) = settings_path_candidates();
        primary.or(legacy_config_dir).ok_or_else(|| {
            anyhow::anyhow!("Failed to resolve settings path: no config directory found.")
        })
    }

    pub fn read_path() -> Result<PathBuf> {
        let (primary, legacy_home, legacy_config) = settings_path_candidates();
        resolve_settings_path_from_candidates(primary, legacy_home, legacy_config)
    }

    pub fn select_launch_config(path: &Path) -> Result<()> {
        let path = codewhale_config::resolve_config_path(Some(path.to_owned()))?;
        let (primary, _, _) = settings_path_candidates_for_config(&path);
        if let Some(primary) = primary {
            codewhale_config::resolve_config_path(Some(primary))?;
        }
        anyhow::ensure!(
            LAUNCH_CONFIG.get_or_init(|| path.clone()) == &path,
            "settings profile already selected for this process"
        );
        Ok(())
    }

    /// Load settings from disk, or return defaults if not found
    pub fn load() -> Result<Self> {
        let mut settings = Self::load_persisted()?;
        settings.apply_env_overrides();
        Ok(settings)
    }

    /// Load settings for a diagnostic without migrating a legacy file.
    ///
    /// This preserves the same candidate precedence, parser normalization, and
    /// environment overlays as [`Settings::load`]. Unlike an interactive
    /// startup, diagnostics must not create `~/.codewhale/settings.toml` just
    /// because they inspected a legacy platform settings file.
    pub fn load_read_only() -> Result<Self> {
        let mut settings = Self::load_persisted_read_only()?;
        settings.apply_env_overrides();
        Ok(settings)
    }

    /// Read archived route preferences from the user-global settings store.
    ///
    /// Canonical config migration must not inherit a project config's sibling
    /// settings or runtime environment overlays, and must not migrate files.
    pub fn load_legacy_route_preferences_read_only() -> Result<Self> {
        let (primary, legacy_home, legacy_config_dir) = settings_path_candidates_for_scope(false);
        let settings = Self::load_persisted_from_candidates_with_migration(
            primary,
            legacy_home,
            legacy_config_dir,
            false,
        )?;
        // Interactive readers may recover with defaults, but migration must
        // not commit those defaults as if the archived selection were read.
        anyhow::ensure!(settings.load_error.is_none(), "settings.toml: invalid TOML");
        Ok(settings)
    }

    /// Load the normalized values stored on disk without terminal/runtime
    /// overlays. Configuration editors use this path so a value labelled
    /// "saved" never silently reports a tmux, SSH, or accessibility override.
    pub fn load_persisted() -> Result<Self> {
        with_settings_transaction(SettingsTransaction::load)
    }

    /// Load persisted values while the caller already holds the settings
    /// process mutex and adjacent file lock.
    fn load_persisted_locked() -> Result<Self> {
        let (primary, legacy_home, legacy_config_dir) = settings_path_candidates();
        Self::load_persisted_from_candidates(primary, legacy_home, legacy_config_dir)
    }

    /// Load normalized disk values for a diagnostic without creating a
    /// primary settings file from a legacy fallback.
    pub fn load_persisted_read_only() -> Result<Self> {
        let (primary, legacy_home, legacy_config_dir) = settings_path_candidates();
        Self::load_persisted_from_candidates_with_migration(
            primary,
            legacy_home,
            legacy_config_dir,
            false,
        )
    }

    pub fn diagnostic_for_config(config: &Path) -> Result<Option<String>> {
        let (primary, legacy_home, legacy_config_dir) = settings_path_candidates_for_config(config);
        let settings = Self::load_persisted_from_candidates_with_migration(
            primary,
            legacy_home,
            legacy_config_dir,
            false,
        )?;
        Ok(settings.load_error)
    }

    fn load_persisted_from_candidates(
        primary: Option<PathBuf>,
        legacy_home: Option<PathBuf>,
        legacy_config_dir: Option<PathBuf>,
    ) -> Result<Self> {
        Self::load_persisted_from_candidates_with_migration(
            primary,
            legacy_home,
            legacy_config_dir,
            true,
        )
    }

    fn load_persisted_from_candidates_with_migration(
        primary: Option<PathBuf>,
        legacy_home: Option<PathBuf>,
        legacy_config_dir: Option<PathBuf>,
        migrate_legacy_file: bool,
    ) -> Result<Self> {
        #[cfg(any(test, all(feature = "test-thread-scoped-state", debug_assertions)))]
        {
            crate::test_support::with_test_state_io_lock(|| {
                Self::load_persisted_from_candidates_with_migration_unlocked(
                    primary,
                    legacy_home,
                    legacy_config_dir,
                    migrate_legacy_file,
                )
            })
        }
        #[cfg(not(any(test, all(feature = "test-thread-scoped-state", debug_assertions))))]
        Self::load_persisted_from_candidates_with_migration_unlocked(
            primary,
            legacy_home,
            legacy_config_dir,
            migrate_legacy_file,
        )
    }

    fn load_persisted_from_candidates_with_migration_unlocked(
        primary: Option<PathBuf>,
        legacy_home: Option<PathBuf>,
        legacy_config_dir: Option<PathBuf>,
        migrate_legacy_file: bool,
    ) -> Result<Self> {
        let write_path = primary
            .as_ref()
            .cloned()
            .or_else(|| legacy_config_dir.clone())
            .ok_or_else(|| {
                anyhow::anyhow!("Failed to resolve settings path: no config directory found.")
            })?;
        let tui_prefs_path =
            tui_prefs_path_from_settings_candidates(primary.as_deref(), legacy_home.as_deref());
        let read_path =
            resolve_settings_path_from_candidates(primary, legacy_home, legacy_config_dir)
                .unwrap_or_else(|_| write_path.clone());

        let mut explicit_keys = std::collections::BTreeSet::new();
        let mut settings = if !read_path.exists() {
            Self::default()
        } else {
            let content = std::fs::read_to_string(&read_path)
                .with_context(|| format!("Failed to read settings from {}", read_path.display()))?;
            let parsed_document = toml::from_str::<toml::Value>(&content).ok();
            let mut s: Settings = match toml::from_str(&content) {
                Ok(s) => s,
                Err(e) => {
                    let path = codewhale_config::quote_os_path(&read_path);
                    let location = e.span().map_or_else(
                        || "position unknown".to_owned(),
                        |span| codewhale_config::masked_toml_location(&content, span.start),
                    );
                    let diagnostic = format!("{path}: invalid settings at {location}");
                    tracing::warn!("{diagnostic} (using defaults)");
                    Self {
                        load_error: Some(diagnostic),
                        ..Self::default()
                    }
                }
            };
            // Which keys the document named itself. An explicit value is user
            // intent and always wins over a default or a migrated one.
            explicit_keys.extend(
                parsed_document
                    .as_ref()
                    .and_then(toml::Value::as_table)
                    .into_iter()
                    .flat_map(|table| table.keys().cloned()),
            );
            // A persisted threshold is itself an explicit request for
            // auto-compaction. Older versions accepted this setting while
            // leaving the default `auto_compact = false`, silently turning the
            // requested trigger into a no-op. Preserve an explicit boolean
            // opt-out, but make threshold-only files effective on load.
            s.auto_compact_explicit = parsed_document
                .as_ref()
                .is_some_and(auto_compact_explicitly_configured_in_document);
            s.rail_panel_explicit = explicit_keys.contains("rail_panel");
            s.work_surface_placement_explicit = explicit_keys.contains("work_surface_placement");
            if parsed_document.as_ref().is_some_and(|document| {
                document.as_table().is_some_and(|table| {
                    !table.contains_key("auto_compact")
                        && (table.contains_key("auto_compact_threshold")
                            || table.contains_key("auto_compact_threshold_percent"))
                })
            }) {
                s.auto_compact = true;
            }

            // Compat boundary (2026-09-02): `ocean_treatment` was a modifier
            // on `theme`; the painted field is now the `underwater` theme
            // itself. Fold any persisted deepsea treatment into
            // `theme = "underwater"`, then drop the retired key on the next
            // ordinary save (the struct simply has no such field).
            if let Some(_treatment) = parsed_document
                .as_ref()
                .and_then(toml::Value::as_table)
                .and_then(|table| table.get("ocean_treatment"))
                .and_then(toml::Value::as_str)
                .filter(|treatment| {
                    matches!(
                        treatment.trim().to_ascii_lowercase().as_str(),
                        "deepsea" | "underwater" | "ombre" | "gradient" | "classic"
                    )
                })
            {
                s.theme = "underwater".to_string();
            }

            // "yolo" used to bundle two independent choices: Agent mode and
            // unrestricted approvals.  Keep that behavior on upgrade, but
            // store/show the two choices explicitly so Settings does not claim
            // the app starts in a fictional mode.
            let legacy_yolo_default = s.default_mode.trim().eq_ignore_ascii_case("yolo");
            s.legacy_yolo_default = legacy_yolo_default;
            s.legacy_operate_default = matches!(
                s.default_mode.trim().to_ascii_lowercase().as_str(),
                "operate" | "operation" | "ops"
            );
            s.default_mode = if legacy_yolo_default {
                "agent".to_string()
            } else {
                normalize_mode(&s.default_mode).to_string()
            };
            s.composer_density = normalize_composer_density(&s.composer_density).to_string();
            s.transcript_spacing = normalize_transcript_spacing(&s.transcript_spacing).to_string();
            s.tool_collapse_mode = normalize_tool_collapse_mode(&s.tool_collapse_mode).to_string();
            s.sidebar_focus = normalize_sidebar_focus(&s.sidebar_focus).to_string();
            // Rail unification (0.9.4) migration: the classic sidebar is
            // gone, so its settings carry forward instead of stranding.
            migrate_sidebar_settings_to_rail(&mut s);
            s.status_indicator = normalize_status_indicator(&s.status_indicator).to_string();
            s.work_surface_placement =
                normalize_work_surface_placement(&s.work_surface_placement).to_string();
            s.rail_panel = normalize_rail_panel(&s.rail_panel).to_string();
            // Migrate the unreadable 2..=4 legacy range in memory. The next
            // ordinary settings transaction persists the normalized value;
            // loading settings remains a read-only operation.
            s.work_surface_top_height = s
                .work_surface_top_height
                .clamp(WORK_SURFACE_TOP_HEIGHT_MIN, WORK_SURFACE_TOP_HEIGHT_MAX);
            s.work_surface_side_width = s
                .work_surface_side_width
                .clamp(WORK_SURFACE_SIDE_WIDTH_MIN, WORK_SURFACE_SIDE_WIDTH_MAX);
            s.inline_diffs = normalize_inline_diffs(&s.inline_diffs).to_string();
            s.synchronized_output =
                normalize_synchronized_output(&s.synchronized_output).to_string();
            s.locale = normalize_configured_locale(&s.locale)
                .unwrap_or("auto")
                .to_string();
            s.background_color = normalize_optional_background_color(s.background_color.as_deref());
            s.theme = normalize_settings_theme(&s.theme);
            s.default_model = s.default_model.as_deref().and_then(|value| {
                let trimmed = value.trim();
                codewhale_config::route::resolve_model(
                    codewhale_config::ProviderKind::Deepseek,
                    trimmed,
                    None,
                )
                .ok()
                .map(|_| {
                    if trimmed.eq_ignore_ascii_case("auto") {
                        "auto".to_string()
                    } else {
                        trimmed.to_string()
                    }
                })
            });
            s.reasoning_effort = s
                .reasoning_effort
                .as_deref()
                .and_then(|value| normalize_reasoning_effort_setting(value).ok().flatten());
            s.permission_posture = s
                .permission_posture
                .as_deref()
                .and_then(normalize_permission_posture);
            if legacy_yolo_default && s.permission_posture.is_none() {
                s.permission_posture = Some("full-access".to_string());
            }
            s.sandbox_mode = s.sandbox_mode.as_deref().and_then(normalize_sandbox_mode);
            s
        };
        if !settings.work_surface_top_migrated && settings.work_surface_placement == "bottom" {
            settings.work_surface_placement = "top".into();
        }
        settings.work_surface_bottom_migrated = true;
        settings.work_surface_top_migrated = true;
        // The provenance ledger: keys the document named itself came from
        // user config; everything else is the schema default until `set()`,
        // a CLI flag, or a higher layer says otherwise.
        for key in &explicit_keys {
            settings.provenance.insert(key.clone(), Layer::UserConfig);
        }
        if migrate_legacy_file {
            migrate_settings_file_to_primary_if_needed(&write_path, &read_path);
        }
        // One store: fold the dead `tui.toml` in and say what happened.
        if let Some(prefs_path) = tui_prefs_path.filter(|path| path.exists())
            && let Some(receipt) = fold_tui_prefs(
                &mut settings,
                &explicit_keys,
                &prefs_path,
                migrate_legacy_file,
            )
        {
            if migrate_legacy_file && !receipt.folded.is_empty() {
                // The fold is only real once settings.toml owns the value;
                // otherwise the next launch would read the moved-aside file's
                // theme back out of nothing and quietly lose it.
                if let Err(error) = settings.save_to_path(&write_path) {
                    tracing::warn!(
                        "failed to persist folded tui.toml values to {}: {error:#}",
                        write_path.display()
                    );
                }
            }
            if !receipt.is_empty() {
                settings.tui_prefs_migration = Some(receipt);
            }
        }
        Ok(settings)
    }

    /// Whether this load normalized a legacy `default_mode = "yolo"` value.
    ///
    /// This is migration provenance, not a user-facing mode. New writes accept
    /// only Agent or Plan and serialize the independent permission posture.
    pub fn legacy_yolo_default_detected(&self) -> bool {
        self.legacy_yolo_default
    }

    /// Whether this load read a retired `default_mode = "operate"` spelling.
    ///
    /// Migration provenance only: the normalized value on disk is Work, and
    /// startup uses this to explain the change once instead of silently
    /// dropping the mode the user had saved.
    pub fn legacy_operate_default_detected(&self) -> bool {
        self.legacy_operate_default
    }

    /// Receipt for the one-time `tui.toml` fold, when this load performed one.
    pub fn tui_prefs_migration(&self) -> Option<&TuiPrefsMigration> {
        self.tui_prefs_migration.as_ref()
    }

    /// Which layer supplied the in-force value of `key`: the load ledger,
    /// defaulting to [`Layer::Default`] for keys the document never named.
    /// Aliases resolve to their canonical key first, so `/set collapse`
    /// reports the same layer as the `tool_collapse` row.
    pub fn provenance(&self, key: &str) -> Layer {
        let canonical = Self::canonical_key(key).unwrap_or(key);
        self.provenance
            .get(canonical)
            .copied()
            .unwrap_or(Layer::Default)
    }

    /// The persisted field name behind a canonical schema key. Two schema
    /// keys predate their persisted names and cannot be renamed without a
    /// settings.toml migration.
    pub(crate) fn persisted_field_name(canonical: &str) -> &str {
        match canonical {
            "tool_collapse" => "tool_collapse_mode",
            "max_history" => "max_input_history",
            other => other,
        }
    }

    /// The value `key` currently holds in this store, in its written-to-disk
    /// string form — `None` when the key is not a field of this store.
    ///
    /// `Settings` serializes field-for-field to settings.toml, so a document
    /// lookup on the serialized form shares `set`'s key vocabulary instead
    /// of growing a second hand-keyed reader beside it.
    pub fn value(&self, key: &str) -> Option<String> {
        let canonical = Self::canonical_key(key).unwrap_or(key);
        let field = Self::persisted_field_name(canonical);
        let document = toml::Value::try_from(self).ok()?;
        let value = document.as_table()?.get(field)?;
        Some(match value {
            toml::Value::String(text) => text.clone(),
            other => other.to_string(),
        })
    }

    /// Whether the loaded settings document explicitly named `key` — a
    /// persisted user choice rather than an inherited default.
    pub fn is_set(&self, key: &str) -> bool {
        let canonical = Self::canonical_key(key).unwrap_or(key);
        self.provenance
            .get(Self::persisted_field_name(canonical))
            .is_some_and(|layer| *layer == Layer::UserConfig)
    }

    /// Whether the user explicitly persisted an auto-compaction preference.
    /// A threshold is intent to enable compaction unless an explicit boolean
    /// says otherwise. When all three keys are absent, callers may choose a
    /// model-aware default.
    pub fn auto_compact_explicitly_configured() -> bool {
        let candidates = settings_path_candidates();
        #[cfg(any(test, all(feature = "test-thread-scoped-state", debug_assertions)))]
        {
            crate::test_support::with_test_state_io_lock(|| {
                auto_compact_explicitly_configured_from_candidates(candidates)
            })
        }
        #[cfg(not(any(test, all(feature = "test-thread-scoped-state", debug_assertions))))]
        auto_compact_explicitly_configured_from_candidates(candidates)
    }
}

fn auto_compact_explicitly_configured_from_candidates(
    (primary, legacy_home, legacy_config_dir): (Option<PathBuf>, Option<PathBuf>, Option<PathBuf>),
) -> bool {
    let Ok(path) = resolve_settings_path_from_candidates(primary, legacy_home, legacy_config_dir)
    else {
        return false;
    };
    let Ok(content) = std::fs::read_to_string(path) else {
        return false;
    };
    let Ok(value) = toml::from_str::<toml::Value>(&content) else {
        return false;
    };
    auto_compact_explicitly_configured_in_document(&value)
}

fn auto_compact_explicitly_configured_in_document(value: &toml::Value) -> bool {
    value.as_table().is_some_and(|table| {
        table.contains_key("auto_compact")
            || table.contains_key("auto_compact_threshold")
            || table.contains_key("auto_compact_threshold_percent")
    })
}

/// The runtime overlay that forces `low_motion` on, when one wins over the
/// persisted value. Mirrors the precedence of
/// [`Settings::apply_env_overrides`] so a settings surface can name the real
/// owner instead of calling a forced value "saved".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotionOverride {
    NoAnimationsEnv,
    VsCodeTerminal,
    TermiusTerminal,
    SshSession,
    TabbyTerminal,
    LegacyWindowsConsole,
}

impl MotionOverride {
    /// The literal token a person can look for in their environment.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::NoAnimationsEnv => "NO_ANIMATIONS",
            Self::VsCodeTerminal => "TERM_PROGRAM=vscode",
            Self::TermiusTerminal => "TERM_PROGRAM=Termius",
            Self::SshSession => "SSH_CLIENT/SSH_TTY",
            Self::TabbyTerminal => "TERM_PROGRAM=tabby",
            Self::LegacyWindowsConsole => "legacy Windows console",
        }
    }

    /// Whether the override comes from the environment (a variable or an
    /// SSH session) rather than from the terminal program itself.
    #[must_use]
    pub fn is_environment(self) -> bool {
        matches!(self, Self::NoAnimationsEnv | Self::SshSession)
    }
}

/// Detect which runtime overlay forces `low_motion`, in the order
/// [`Settings::apply_env_overrides`] applies them.
#[must_use]
pub fn detect_low_motion_override() -> Option<MotionOverride> {
    let env_nonempty = |name: &str| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    if env_truthy("NO_ANIMATIONS") {
        return Some(MotionOverride::NoAnimationsEnv);
    }
    let term_program = std::env::var("TERM_PROGRAM").unwrap_or_default();
    if term_program.eq_ignore_ascii_case("vscode") {
        return Some(MotionOverride::VsCodeTerminal);
    }
    if term_program == "Termius" {
        return Some(MotionOverride::TermiusTerminal);
    }
    if env_nonempty("SSH_CLIENT") || env_nonempty("SSH_TTY") {
        return Some(MotionOverride::SshSession);
    }
    if term_program.to_ascii_lowercase().contains("tabby") {
        return Some(MotionOverride::TabbyTerminal);
    }
    if detected_legacy_windows_console_host() {
        return Some(MotionOverride::LegacyWindowsConsole);
    }
    None
}

impl Settings {
    /// Apply environment-driven overlays after disk load. Used for
    /// platform a11y signals that should ignore the user's saved
    /// preference (#450). The env values are consulted at startup;
    /// changing them mid-session has no effect because settings are
    /// only re-read on `Settings::load()`.
    pub fn apply_env_overrides(&mut self) {
        if env_truthy("NO_ANIMATIONS") {
            self.low_motion = true;
            self.fancy_animations = false;
        }
        // VS Code (TERM_PROGRAM=vscode, #1356) and a few VTE terminals
        // (#1470) produce visible flicker at 120 FPS. Cap their redraw rate.
        // VS Code's xterm.js renderer also needs decorative
        // motion disabled: the underwater chrome added substantially more
        // independently moving cells than the original #1356 fix covered.
        // Ghostty is deliberately absent from this 30 FPS compatibility lane.
        // Its synchronized GPU renderer gets a dedicated 60 FPS atmosphere
        // cap in display_refresh; putting it here made the restored truecolor
        // ocean visibly step even though the terminal could keep up.
        // Like NO_ANIMATIONS above, this unconditionally overrides any
        // disk-loaded value — consistent precedence: env signals always win.
        let term_program = std::env::var("TERM_PROGRAM")
            .unwrap_or_default()
            .to_ascii_lowercase();
        // Tabby renders through Electron/xterm.js. Its Windows IME bridge
        // can observe cursor-positioning sequences while a frame is still
        // being applied, so use the calmer rendering path there.
        let term_is_tabby = term_program.contains("tabby");
        let term_constrains_frame_rate = term_program == "vscode";
        let vte_env_constrains_frame_rate = std::env::var_os("TILIX_ID")
            .is_some_and(|v| !v.is_empty())
            || std::env::var_os("TERMINATOR_UUID").is_some_and(|v| !v.is_empty());
        if term_constrains_frame_rate || vte_env_constrains_frame_rate {
            self.constrained_frame_rate = true;
        }
        if term_program == "vscode" {
            self.low_motion = true;
            self.fancy_animations = false;
        }

        // Termius (TERM_PROGRAM=Termius) and SSH sessions exhibit the
        // same 120-FPS flicker class as VS Code — the SSH round-trip
        // races ahead of what the remote renderer can flush, so rapid
        // cursor-positioning sequences cycle through input boxes.
        // Drop both to the 30 FPS low-motion cap. Harvested from
        // PR #1479 by @CrepuscularIRIS / autoghclaw (closes #1433).
        //
        // SSH_CLIENT is exported by sshd for every TCP SSH session;
        // SSH_TTY is exported only for interactive PTY logins, so we
        // check both so non-PTY-allocating tools (rsync wrappers, etc.)
        // still pick this up if they end up running the TUI.
        let term_is_termius = std::env::var("TERM_PROGRAM").as_deref() == Ok("Termius");
        let in_ssh_session = std::env::var_os("SSH_CLIENT").is_some_and(|v| !v.is_empty())
            || std::env::var_os("SSH_TTY").is_some_and(|v| !v.is_empty());
        if term_is_termius || in_ssh_session {
            self.low_motion = true;
            self.fancy_animations = false;
        }
        if term_is_tabby {
            self.low_motion = true;
            self.fancy_animations = false;
            self.constrained_frame_rate = true;
            if self.synchronized_output.eq_ignore_ascii_case("auto") {
                self.synchronized_output = "off".to_string();
            }
        }

        // Multiplexers need a bounded redraw rate, not a different product.
        // Preserve authored motion and let the frame limiter protect tmux /
        // screen; NO_ANIMATIONS remains the explicit hard-off contract.
        let in_terminal_multiplexer = std::env::var_os("TMUX").is_some_and(|v| !v.is_empty())
            || std::env::var_os("STY").is_some_and(|v| !v.is_empty());
        if in_terminal_multiplexer {
            self.constrained_frame_rate = true;
        }

        // Plain Windows PowerShell / cmd.exe under legacy ConHost exposes none
        // of the modern terminal markers below. Keep rendering calmer there:
        // lower the motion rate, disable animated chrome, and avoid DEC 2026
        // synchronized-output wrapping unless the user explicitly forced it on.
        if detected_legacy_windows_console_host() {
            self.low_motion = true;
            self.fancy_animations = false;
            if self.synchronized_output.eq_ignore_ascii_case("auto") {
                self.synchronized_output = "off".to_string();
            }
        }

        // Ptyxis 50.x (the new default terminal on Ubuntu 26.04) ships with
        // VTE 0.84.x which mishandles DEC mode 2026 synchronized output: the
        // begin/end pair is parsed but each wrapped frame still triggers a
        // full-viewport flash on the GPU compositor side, so any TUI that
        // uses DEC 2026 to avoid tearing instead gets visible flicker on
        // every redraw. gnome-terminal 3.58 on the same VTE renders cleanly,
        // so we can't broaden the opt-out to all VTE-based terminals —
        // only the Ptyxis-specific signals trigger it. Confirmed
        // user-visible regression starting with Ubuntu 26.04's default
        // terminal swap; cargo-installed binaries are not exempt because
        // the bug is in the terminal, not the binary.
        //
        // Only flip `auto` to `off`; respect an explicit `"on"` so users
        // who upgrade Ptyxis or want to confirm the fix landed upstream
        // can override the heuristic from the persisted settings.toml or
        // `/set synchronized_output on`.
        if self.synchronized_output.eq_ignore_ascii_case("auto") && detected_ptyxis_terminal() {
            self.synchronized_output = "off".to_string();
        }
    }

    /// Run one atomic load → mutate → save cycle against `settings.toml`.
    ///
    /// **Every writer that reads the whole file, changes some fields, and writes
    /// the whole file back must go through here** (or through
    /// [`SettingsTransaction`] for the multi-step shape). `save` serializes the
    /// complete struct, so two unsynchronized writers that each did their own
    /// `load_persisted` will each write back the *other's* pre-image: whichever
    /// saves last silently reverts the other's field. Locking `save` alone does
    /// not help, because the stale read already happened before the lock.
    ///
    /// Two locks are taken (see [`with_settings_transaction`]): a process-wide
    /// mutex keyed by the resolved settings path, which covers writers that
    /// never share an object — a background startup-default drain and a
    /// synchronous Shift+Tab permission write, the concrete pair that lost
    /// `default_mode` / `permission_posture` against each other — and a
    /// cross-process file lock, which covers a second Codewhale process on the
    /// same home directory.
    ///
    /// The closure must not call `transact`, [`with_settings_transaction`],
    /// `save`, or `load_persisted` itself — the lock is not re-entrant. Use
    /// [`with_settings_transaction`] when you need more than one save in one
    /// critical section.
    pub fn transact<T>(mutate: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        with_settings_transaction(|transaction| {
            let mut settings = transaction.load()?;
            let value = mutate(&mut settings)?;
            transaction.save(&settings)?;
            Ok(value)
        })
    }

    /// [`Self::transact`] for a mutation that may decide there is nothing to
    /// write. Returning `None` abandons the transaction without touching disk,
    /// so a "flag already set" early return does not rewrite the file.
    pub fn transact_opt<T>(
        mutate: impl FnOnce(&mut Self) -> Result<Option<T>>,
    ) -> Result<Option<T>> {
        with_settings_transaction(|transaction| {
            let mut settings = transaction.load()?;
            let Some(value) = mutate(&mut settings)? else {
                return Ok(None);
            };
            transaction.save(&settings)?;
            Ok(Some(value))
        })
    }

    /// Apply the same reasoning-preference precedence as interactive `App`
    /// construction to non-TUI runtimes.
    ///
    /// `/model` and the config editor persist this preference in `settings.toml`.
    /// Exec, review, workflow, ACP, and runtime-thread launches all begin with a
    /// `Config`, so copying the saved value here keeps those entry points from
    /// silently falling back to a route classifier or an older config.toml value.
    pub fn apply_reasoning_preference(&self, config: &mut crate::config::Config) {
        let Some(reasoning_effort) = self.reasoning_effort.as_ref() else {
            return;
        };
        if config.reasoning_before_saved_preference.is_none() {
            config.reasoning_before_saved_preference = Some((
                config.reasoning_effort.clone(),
                config.reasoning_effort_is_explicit(),
            ));
        }
        config.reasoning_effort = Some(reasoning_effort.clone());
        config.reasoning_effort_inferred_from_legacy_alias = false;
    }

    /// Bring a saved reasoning preference in line with a level chosen in
    /// config.toml, which it would otherwise outrank. Without one, nothing is
    /// written.
    pub fn replace_saved_reasoning_preference(value: &str) -> Result<()> {
        Self::transact_opt(|settings| {
            if settings.reasoning_effort.is_none() {
                return Ok(None);
            }
            settings.set("reasoning_effort", value).map(Some)
        })
        .map(|_| ())
    }

    /// Save settings to disk as a standalone, fully locked write.
    ///
    /// Prefer [`Self::transact`]: calling this on a `Settings` that was loaded
    /// outside a transaction writes back a snapshot that may already be stale
    /// for every field the caller did *not* mean to change. This entry point
    /// still takes both locks, so the bytes it writes are never interleaved with
    /// another writer's — it just cannot fix a stale read that already happened.
    ///
    /// Not callable from inside a transaction: the cross-process lock is not
    /// re-entrant, so a nested acquisition would deadlock against itself. Inside
    /// a critical section use [`SettingsTransaction::save`].
    #[cfg(any(test, feature = "test-support"))]
    pub fn save(&self) -> Result<()> {
        with_settings_transaction(|transaction| transaction.save(self))
    }

    /// The write half of a settings transaction: serialize, merge comments, and
    /// replace the file atomically. The caller already holds both the
    /// process-wide mutex and the cross-process file lock.
    fn save_locked(&self, path: &Path) -> Result<()> {
        #[cfg(any(test, all(feature = "test-thread-scoped-state", debug_assertions)))]
        {
            crate::test_support::with_test_state_io_lock(|| self.save_to_path(path))
        }
        #[cfg(not(any(test, all(feature = "test-thread-scoped-state", debug_assertions))))]
        self.save_to_path(path)
    }

    fn save_to_path(&self, path: &Path) -> Result<()> {
        // Parse-error fallback values keep the UI usable, but cannot replace
        // the unreadable document. Do not echo its potentially private text.
        anyhow::ensure!(self.load_error.is_none(), "settings.toml: invalid TOML");
        // Create config directory if it doesn't exist
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).with_context(|| {
                format!("Failed to create config directory {}", parent.display())
            })?;
        }

        let mut serialized =
            toml::to_string_pretty(self).context("Failed to serialize settings")?;
        let inherited_default_mode = self.default_mode
            == codewhale_config::AppMode::Agent.as_setting()
            && self.provenance("default_mode") == Layer::Default;
        if !self.auto_compact_explicit || inherited_default_mode {
            let mut document = serialized
                .parse::<toml_edit::DocumentMut>()
                .context("Failed to prepare settings for persistence")?;
            if !self.auto_compact_explicit {
                document.remove("auto_compact");
                document.remove("auto_compact_threshold_percent");
            }
            if inherited_default_mode {
                document.remove("default_mode");
            }
            serialized = document.to_string();
        }
        let body = if path.exists() {
            let raw = std::fs::read_to_string(path)
                .with_context(|| format!("Failed to read settings at {}", path.display()))?;
            codewhale_config::merge_and_preserve_comments(&serialized, &raw).unwrap_or_else(|e| {
                tracing::warn!("failed to merge settings comments, saving without them: {e:#}");
                serialized
            })
        } else {
            serialized
        };
        atomically_replace_settings_file(path, body.as_bytes())
    }

    /// Canonical schema key for a `set()` spelling: the first pattern of each
    /// match arm below. `None` means `set()` rejects the spelling, so the
    /// ledger never learns it. Keep in sync with the arms — the
    /// `set_marks_session_provenance` test enforces it per spelling.
    pub fn canonical_key(key: &str) -> Option<&'static str> {
        Some(match key {
            "auto_compact" | "compact" => "auto_compact",
            "auto_compact_threshold" | "auto_compact_threshold_percent" => {
                "auto_compact_threshold_percent"
            }
            "calm_mode" | "calm" => "calm_mode",
            "pet_mode" => "pet_mode",
            "tool_collapse" | "tool_collapse_mode" | "collapse" => "tool_collapse",
            "low_motion" | "motion" => "low_motion",
            "fancy_animations" | "fancy" | "animations" => "fancy_animations",
            "focus_texture" | "texture" => "focus_texture",
            "work_surface_placement" | "work_surface" | "work_rail" => "work_surface_placement",
            "work_surface_compact" => "work_surface_compact",
            "rail_panel" | "rail" => "rail_panel",
            "work_surface_top_height" | "work_top_height" => "work_surface_top_height",
            "work_surface_side_width" | "work_side_width" => "work_surface_side_width",
            "bracketed_paste" | "paste" => "bracketed_paste",
            "paste_burst_detection" | "paste_burst" => "paste_burst_detection",
            "mention_menu_limit" | "mention_limit" => "mention_menu_limit",
            "mention_walk_depth" | "mention_depth" | "completions_walk_depth" => {
                "mention_walk_depth"
            }
            "mention_menu_behavior" | "mention_behavior" | "mention_menu" => {
                "mention_menu_behavior"
            }
            "show_thinking" | "thinking" => "show_thinking",
            "thinking_default_expanded" | "thinking_expanded" => "thinking_default_expanded",
            "thinking_preview_lines" | "thinking_preview" => "thinking_preview_lines",
            "thinking_highlight" | "reasoning_highlight" => "thinking_highlight",
            "help_expand_groups" | "help_expanded" => "help_expand_groups",
            "contextual_tips" => "contextual_tips",
            "pin_last_prompt" | "pin_prompt" => "pin_last_prompt",
            "show_tool_details" | "tool_details" => "show_tool_details",
            "inline_diffs" | "inline_diff" | "diffs" => "inline_diffs",
            "inline_diff_external_paths" | "inline_diff_external" | "external_paths" => {
                "inline_diff_external_paths"
            }
            "locale" | "language" => "locale",
            "theme" | "ui_theme" => "theme",
            "background_color" | "background" | "bg" => "background_color",
            "chrome_density" => "chrome_density",
            "composer_density" | "composer" => "composer_density",
            "composer_border" | "border" => "composer_border",
            "composer_multiline_mode" | "multiline_mode" | "multiline" => "composer_multiline_mode",
            "history_suggestions" => "history_suggestions",
            "composer_vim_mode" | "vim_mode" | "vim" => "composer_vim_mode",
            "transcript_spacing" | "spacing" => "transcript_spacing",
            "status_indicator" | "indicator" => "status_indicator",
            "synchronized_output" | "sync_output" | "sync" => "synchronized_output",
            "workspace_follow_symlinks" | "follow_symlinks" => "workspace_follow_symlinks",
            "default_mode" | "mode" => "default_mode",
            "context_panel" | "context" | "session_panel" => "context_panel",
            "sessions_rail" | "sessions_panel" | "session_rail" => "sessions_rail",
            "agent_view_on_start" | "agent_view" => "agent_view_on_start",
            "session_auto_resume" | "auto_resume" => "session_auto_resume",
            "archive_idle" => "archive_idle",
            "cost_currency" | "currency" => "cost_currency",
            "max_history" | "history" => "max_history",
            "default_model" | "model" => "default_model",
            "reasoning_effort" | "effort" => "reasoning_effort",
            "permission_posture" | "permissions" => "permission_posture",
            "sandbox_mode" | "sandbox" | "filesystem_sandbox" => "sandbox_mode",
            "whale_name" => "whale_name",
            "whale_color" | "whale_colour" => "whale_color",
            _ => return None,
        })
    }

    pub fn remove_observed_override(key: &str, expected: Option<&str>) -> Result<PathBuf> {
        Self::edit_observed_key(key, None, Some(ObservedOverride::Value(expected)))
    }

    pub fn remove_observed_default_mode(expected: &str) -> Result<PathBuf> {
        Self::edit_observed_key(
            "default_mode",
            None,
            Some(ObservedOverride::DefaultMode(expected)),
        )
    }

    pub fn edit_persisted_key(key: &str, value: Option<&str>) -> Result<PathBuf> {
        Self::edit_observed_key(key, value, None)
    }

    fn edit_observed_key(
        key: &str,
        value: Option<&str>,
        expected: Option<ObservedOverride<'_>>,
    ) -> Result<PathBuf> {
        let key = key.trim();
        let canonical = Self::canonical_key(key).context("unknown settings key")?;
        let field = Self::persisted_field_name(canonical);
        with_settings_transaction(|transaction| {
            let mut settings = transaction.load()?;
            anyhow::ensure!(settings.load_error.is_none(), "settings.toml: invalid TOML");
            if let Some(expected) = &expected {
                let value = match expected {
                    ObservedOverride::Value(value) => *value,
                    ObservedOverride::DefaultMode(value) => Some(*value),
                };
                anyhow::ensure!(
                    settings.is_set(canonical) && settings.value(canonical).as_deref() == value,
                    "the saved setting changed; select the override again"
                );
            }
            let path = &transaction.path;
            let raw = match std::fs::read_to_string(path) {
                Ok(raw) => raw,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(error) => return Err(error).context("failed to read settings"),
            };
            let mut doc = raw
                .parse::<toml_edit::DocumentMut>()
                .map_err(|_| anyhow::anyhow!("settings.toml: invalid TOML"))?;
            anyhow::ensure!(
                !matches!(expected, Some(ObservedOverride::DefaultMode(_)))
                    || !doc
                        .get(field)
                        .and_then(toml_edit::Item::as_str)
                        .is_some_and(|mode| mode.trim().eq_ignore_ascii_case("yolo")),
                "the saved mode also controls legacy permissions"
            );
            anyhow::ensure!(
                expected.is_none()
                    || doc.contains_key(field)
                    || (canonical == "auto_compact_threshold_percent"
                        && doc.contains_key("auto_compact_threshold")),
                "the observed field is not in the writable settings document"
            );
            doc.remove("behavioral_tip_impressions");
            if let Some(input) = value {
                settings.set(key, input)?;
                let values = toml::to_string(&settings)?.parse::<toml_edit::DocumentMut>()?;
                if let Some(value) = values.get(field).and_then(toml_edit::Item::as_value) {
                    codewhale_config::set_config_document_value(&mut doc, &[field], value.clone())?;
                } else {
                    codewhale_config::unset_config_document_value(&mut doc, &[field])?;
                }
                if canonical == "work_surface_placement" {
                    for flag in ["work_surface_bottom_migrated", "work_surface_top_migrated"] {
                        codewhale_config::set_config_document_value(&mut doc, &[flag], true)?;
                    }
                }
                if canonical == "theme" {
                    codewhale_config::unset_config_document_value(&mut doc, &["ocean_treatment"])?;
                }
                if canonical == "auto_compact_threshold_percent" && doc.contains_key("auto_compact")
                {
                    codewhale_config::set_config_document_value(
                        &mut doc,
                        &["auto_compact"],
                        settings.auto_compact,
                    )?;
                }
            } else {
                codewhale_config::unset_config_document_value(&mut doc, &[field])?;
            }
            if canonical == "auto_compact_threshold_percent" {
                codewhale_config::unset_config_document_value(
                    &mut doc,
                    &["auto_compact_threshold"],
                )?;
            }
            let body = doc.to_string();
            if body != raw {
                atomically_replace_settings_file(path, body.as_bytes())?;
            }
            Ok(path.clone())
        })
    }

    pub fn set(&mut self, key: &str, value: &str) -> Result<()> {
        // The ledger learns the canonical key only when the write below
        // succeeds: a rejected value leaves the previous layer in force.
        let canonical = Self::canonical_key(key);
        match key {
            "auto_compact" | "compact" => {
                self.auto_compact = parse_bool(value)?;
                self.auto_compact_explicit = true;
            }
            "auto_compact_threshold" | "auto_compact_threshold_percent" => {
                self.auto_compact_threshold_percent =
                    parse_percent_setting("auto_compact_threshold_percent", value)?;
                self.auto_compact = true;
                self.auto_compact_explicit = true;
            }
            "calm_mode" | "calm" => {
                self.calm_mode = parse_bool(value)?;
            }
            "pet_mode" => {
                self.pet_mode = parse_bool(value)?;
            }
            "tool_collapse" | "tool_collapse_mode" | "collapse" => {
                let normalized = normalize_tool_collapse_mode(value);
                if !matches!(normalized, "compact" | "expanded" | "calm") {
                    return Err(anyhow::anyhow!(
                        "Failed to update setting: invalid tool collapse mode '{value}'. Expected: compact, expanded, or calm."
                    ));
                }
                self.tool_collapse_mode = normalized.to_string();
            }
            "low_motion" | "motion" => {
                self.low_motion = parse_bool(value)?;
            }
            "fancy_animations" | "fancy" | "animations" => {
                self.fancy_animations = parse_bool(value)?;
            }
            "focus_texture" | "texture" => {
                let normalized = value.trim().to_ascii_lowercase();
                if !matches!(normalized.as_str(), "off" | "scrim" | "grain") {
                    anyhow::bail!(
                        "Failed to update setting: invalid focus texture '{value}'. Expected: off, scrim, or grain."
                    );
                }
                self.focus_texture = normalized;
            }
            "work_surface_placement" | "work_surface" | "work_rail" => {
                let normalized = value.trim().to_ascii_lowercase();
                if !matches!(
                    normalized.as_str(),
                    "top" | "bottom" | "left" | "right" | "off"
                ) {
                    anyhow::bail!(
                        "Failed to update setting: invalid work surface placement '{value}'. Expected: top, bottom, left, right, or off."
                    );
                }
                self.work_surface_placement = normalized;
                self.work_surface_bottom_migrated = true;
                self.work_surface_top_migrated = true;
            }
            "work_surface_compact" => {
                self.work_surface_compact = parse_bool(value)?;
            }
            "rail_panel" | "rail" => {
                let normalized = value.trim().to_ascii_lowercase();
                // `pinned` stays accepted as a setting word; it folds into
                // the tasks view exactly like the load-time migration.
                if !matches!(
                    normalized.as_str(),
                    "tasks"
                        | "agents"
                        | "background"
                        | "terminal"
                        | "files"
                        | "notepad"
                        | "context"
                        | "git"
                        | "price"
                        | "watch"
                        | "pinned"
                ) {
                    anyhow::bail!(
                        "Failed to update setting: invalid workbar panel '{value}'. Expected: tasks, agents, background, terminal, files, notepad, context, git, or price."
                    );
                }
                self.rail_panel = normalize_rail_panel(&normalized).to_string();
                self.rail_panel_explicit = true;
            }
            "work_surface_top_height" | "work_top_height" => {
                self.work_surface_top_height = parse_u16_range(
                    "work_surface_top_height",
                    value,
                    WORK_SURFACE_TOP_HEIGHT_MIN,
                    WORK_SURFACE_TOP_HEIGHT_MAX,
                )?;
            }
            "work_surface_side_width" | "work_side_width" => {
                self.work_surface_side_width = parse_u16_range(
                    "work_surface_side_width",
                    value,
                    WORK_SURFACE_SIDE_WIDTH_MIN,
                    WORK_SURFACE_SIDE_WIDTH_MAX,
                )?;
            }
            "bracketed_paste" | "paste" => {
                self.bracketed_paste = parse_bool(value)?;
            }
            "paste_burst_detection" | "paste_burst" => {
                self.paste_burst_detection = parse_bool(value)?;
            }
            "mention_menu_limit" | "mention_limit" => {
                self.mention_menu_limit = parse_usize_setting("mention_menu_limit", value)?;
            }
            "mention_walk_depth" | "mention_depth" | "completions_walk_depth" => {
                self.mention_walk_depth = parse_usize_setting("mention_walk_depth", value)?;
            }
            "mention_menu_behavior" | "mention_behavior" | "mention_menu" => {
                self.mention_menu_behavior = normalize_mention_menu_behavior(value)?;
            }
            "show_thinking" | "thinking" => {
                self.show_thinking = parse_bool(value)?;
            }
            "thinking_default_expanded" | "thinking_expanded" => {
                self.thinking_default_expanded = parse_bool(value)?;
            }
            "thinking_preview_lines" | "thinking_preview" => {
                self.thinking_preview_lines = parse_usize_setting("thinking_preview_lines", value)?
                    .min(THINKING_PREVIEW_LINES_MAX);
            }
            "thinking_highlight" | "reasoning_highlight" => {
                self.thinking_highlight = parse_bool(value)?;
            }
            "help_expand_groups" | "help_expanded" => {
                self.help_expand_groups = parse_bool(value)?;
            }
            "contextual_tips" => {
                self.contextual_tips = parse_bool(value)?;
            }
            "pin_last_prompt" | "pin_prompt" => {
                self.pin_last_prompt = parse_bool(value)?;
            }
            "show_tool_details" | "tool_details" => {
                self.show_tool_details = parse_bool(value)?;
            }
            "inline_diffs" | "inline_diff" | "diffs" => {
                let normalized = value.trim().to_ascii_lowercase();
                if !matches!(normalized.as_str(), "full" | "summary" | "off") {
                    anyhow::bail!(
                        "Failed to update setting: invalid inline diff mode '{value}'. Expected: full, summary, or off."
                    );
                }
                self.inline_diffs = normalized;
            }
            "inline_diff_external_paths" | "inline_diff_external" | "external_paths" => {
                self.inline_diff_external_paths = parse_bool(value)?;
            }
            "locale" | "language" => {
                let Some(locale) = normalize_configured_locale(value) else {
                    anyhow::bail!(
                        "Failed to update setting: invalid locale '{value}'. Expected: {}.",
                        codewhale_localization::configured_locale_values(", ")
                    );
                };
                self.locale = locale.to_string();
            }
            "theme" | "ui_theme" => {
                self.theme = normalize_theme_setting(value).map_err(anyhow::Error::msg)?;
            }
            "background_color" | "background" | "bg" => {
                self.background_color = normalize_background_color_setting(value)?;
            }
            "chrome_density" => {
                self.chrome_density = match value.trim().to_ascii_lowercase().as_str() {
                    "comfortable" => ChromeDensity::Comfortable,
                    "quiet" => ChromeDensity::Quiet,
                    _ => anyhow::bail!("Expected chrome_density to be comfortable or quiet"),
                };
            }
            "composer_density" | "composer" => {
                let normalized = normalize_composer_density(value);
                if !["compact", "comfortable", "spacious"].contains(&normalized) {
                    anyhow::bail!(
                        "Failed to update setting: invalid composer density '{value}'. Expected: compact, comfortable, spacious."
                    );
                }
                self.composer_density = normalized.to_string();
            }
            "composer_border" | "border" => {
                self.composer_border = parse_bool(value)?;
            }
            "composer_multiline_mode" | "multiline_mode" | "multiline" => {
                self.composer_multiline_mode = parse_bool(value)?;
            }
            "history_suggestions" => {
                self.history_suggestions = parse_bool(value)?;
            }
            "composer_vim_mode" | "vim_mode" | "vim" => {
                let normalized = value.trim().to_ascii_lowercase();
                if !["vim", "normal"].contains(&normalized.as_str()) {
                    anyhow::bail!(
                        "Failed to update setting: invalid composer vim mode '{value}'. Expected: normal, vim."
                    );
                }
                self.composer_vim_mode = normalized;
            }
            "transcript_spacing" | "spacing" => {
                let normalized = normalize_transcript_spacing(value);
                if !["compact", "comfortable", "spacious"].contains(&normalized) {
                    anyhow::bail!(
                        "Failed to update setting: invalid transcript spacing '{value}'. Expected: compact, comfortable, spacious."
                    );
                }
                self.transcript_spacing = normalized.to_string();
            }
            "status_indicator" | "indicator" => {
                let normalized = normalize_status_indicator(value);
                if !["cw", "whale", "dots", "off"].contains(&normalized) {
                    anyhow::bail!(
                        "Failed to update setting: invalid status indicator '{value}'. Expected: cw, whale, dots, off."
                    );
                }
                self.status_indicator = normalized.to_string();
            }
            "synchronized_output" | "sync_output" | "sync" => {
                let normalized = normalize_synchronized_output(value);
                if !["auto", "on", "off"].contains(&normalized) {
                    anyhow::bail!(
                        "Failed to update setting: invalid synchronized_output '{value}'. Expected: auto, on, off."
                    );
                }
                self.synchronized_output = normalized.to_string();
            }
            "workspace_follow_symlinks" | "follow_symlinks" => {
                self.workspace_follow_symlinks = parse_bool(value)?;
            }
            "default_mode" | "mode" => {
                // Work (wire: agent) and Plan are the startup modes. yolo and
                // the retired operate spellings stay accepted aliases of Work.
                self.default_mode = match value.trim().to_ascii_lowercase().as_str() {
                    "agent" | "normal" | "act" | "work" | "edit" => "agent".to_string(),
                    "plan" => "plan".to_string(),
                    "operate" | "operation" | "ops" => "agent".to_string(),
                    _ => anyhow::bail!(
                        "Failed to update setting: invalid mode '{value}'. Expected: work (agent) or plan."
                    ),
                };
            }
            "context_panel" | "context" | "session_panel" => {
                self.context_panel = parse_bool(value)?;
            }
            "sessions_rail" | "sessions_panel" | "session_rail" => {
                self.sessions_rail = parse_bool(value)?;
            }
            "agent_view_on_start" | "agent_view" => {
                self.agent_view_on_start = parse_bool(value)?;
            }
            "session_auto_resume" | "auto_resume" => {
                self.session_auto_resume = parse_bool(value)?;
            }
            "archive_idle" => {
                anyhow::ensure!(
                    codewhale_config::settings_schema::setting("archive_idle")
                        .and_then(|field| field.option(value))
                        .is_some(),
                    "archive_idle: never, 1, 3, 7, 30"
                );
                self.archive_idle = value.to_owned();
            }
            "cost_currency" | "currency" => {
                let Some(currency) = codewhale_config::pricing::CostCurrency::from_setting(value)
                else {
                    anyhow::bail!(
                        "Failed to update setting: invalid cost currency '{value}'. Expected: usd, cny, rmb, yuan."
                    );
                };
                self.cost_currency = match currency {
                    codewhale_config::pricing::CostCurrency::Usd => "usd",
                    codewhale_config::pricing::CostCurrency::Cny => "cny",
                }
                .to_string();
            }
            "max_history" | "history" => {
                let max: usize = value.parse().map_err(|_| {
                    anyhow::anyhow!(
                        "Failed to update setting: invalid max history '{value}'. Expected a positive number."
                    )
                })?;
                self.max_input_history = max;
            }
            "default_model" | "model" => {
                anyhow::bail!(
                    "Model defaults belong to config.toml. Use /model and choose Remember as my default, or /config model <id> --save."
                );
            }
            "reasoning_effort" | "effort" => {
                self.reasoning_effort = normalize_reasoning_effort_setting(value)?;
            }
            "permission_posture" | "permissions" => {
                self.permission_posture = normalize_permission_posture(value);
                if self.permission_posture.is_none() {
                    anyhow::bail!(
                        "Failed to update setting: invalid permission posture '{value}'. Expected: ask, auto-review, or full-access."
                    );
                }
            }
            "sandbox_mode" | "sandbox" | "filesystem_sandbox" => {
                self.sandbox_mode = normalize_sandbox_mode(value);
                if self.sandbox_mode.is_none() {
                    anyhow::bail!(
                        "Failed to update setting: invalid sandbox_mode '{value}'. Expected: read-only, workspace-write, danger-full-access, or external-sandbox."
                    );
                }
            }
            "whale_name" => {
                self.whale_name =
                    codewhale_command_contract::whale_identity::normalize_whale_name(value)
                        .map_err(|error| anyhow::anyhow!("Failed to update setting: {error}."))?;
            }
            "whale_color" | "whale_colour" => {
                self.whale_color =
                    codewhale_command_contract::whale_identity::normalize_whale_color(value)
                        .map_err(|error| anyhow::anyhow!("Failed to update setting: {error}"))?;
            }
            quota if quota.starts_with(AGENT_QUOTA_KEY_PREFIX) => {
                self.agents.set_quota_key(quota, value)?;
            }
            _ => {
                anyhow::bail!("Failed to update setting: unknown setting '{key}'.");
            }
        }
        if let Some(canonical) = canonical {
            self.provenance
                .insert(canonical.to_string(), Layer::SessionOverride);
        }
        Ok(())
    }

    /// Apply a named settings preset (#3478).
    ///
    /// Presets are the first bundled-settings mechanism: a single name applies a
    /// coherent group of presentation knobs. `calm` is the "beautiful/calm
    /// transcript" preset — it quiets motion and verbose tool output while
    /// **keeping evidence reachable**: thinking stays visible and tool runs stay
    /// expandable (only their inline detail is collapsed), so maintainer/release
    /// work is never blind to failures. Presentation only — no model, provider,
    /// routing, or safety setting is touched. Reuses [`Settings::set`] so each
    /// field goes through the same validation as a single-key set.
    ///
    /// Returns the keys changed, or an error for an unknown preset.
    pub fn apply_preset(&mut self, name: &str) -> Result<Vec<&'static str>> {
        let Some(bundle) = preset_fields(name) else {
            anyhow::bail!("Unknown preset '{}'. Available presets: calm", name.trim());
        };
        let mut changed = Vec::with_capacity(bundle.len());
        for (key, value) in bundle {
            self.set(key, value)?;
            changed.push(*key);
        }
        Ok(changed)
    }

    /// Get all settings as a displayable string
    /// Test-only whole-report renderer; the command renders from [`Self::command_report`].
    #[cfg(any(test, feature = "test-support"))]
    pub fn display(&self, locale: codewhale_localization::Locale) -> String {
        use codewhale_localization::{MessageId, tr};
        let report = self.command_report();
        let mut lines = Vec::new();
        lines.push(tr(locale, MessageId::SettingsTitle).to_string());
        lines.push("─────────────────────────────".to_string());
        lines.extend(report.rows.iter().map(|row| {
            format!(
                "  {:<width$}{}",
                row.label,
                row.value,
                width = row.label_width
            )
        }));
        lines.push(String::new());
        lines.push(format!(
            "{} {}",
            tr(locale, MessageId::SettingsConfigFile),
            report.config_file
        ));
        if !report.from_settings.is_empty() || !report.session_overrides.is_empty() {
            lines.push(String::new());
            if !report.from_settings.is_empty() {
                lines.push(format!(
                    "  from settings.toml: {}",
                    report.from_settings.join(", ")
                ));
            }
            if !report.session_overrides.is_empty() {
                lines.push(format!(
                    "  session override: {}",
                    report.session_overrides.join(", ")
                ));
            }
        }
        lines.join("\n")
    }

    /// Typed `/settings text` report: the command owns the frame and joining.
    #[must_use]
    pub fn command_report(&self) -> codewhale_command_contract::config::CommandSettingsReport {
        let mut rows = Vec::new();
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "auto_compact:".to_string(),
            value: self.auto_compact.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "auto_compact_pct:".to_string(),
            value: format!("{:.0}", self.auto_compact_threshold_percent),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "calm_mode:".to_string(),
            value: self.calm_mode.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "pet_mode:".to_string(),
            value: self.pet_mode.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "tool_collapse:".to_string(),
            value: self.tool_collapse_mode.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "low_motion:".to_string(),
            value: self.low_motion.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "fancy_animations:".to_string(),
            value: self.fancy_animations.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "focus_texture:".to_string(),
            value: self.focus_texture.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "work_surface:".to_string(),
            value: self.work_surface_placement.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "work_surface_compact:".to_string(),
            value: self.work_surface_compact.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "work_top_height:".to_string(),
            value: self.work_surface_top_height.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "work_side_width:".to_string(),
            value: self.work_surface_side_width.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "rail_panel:".to_string(),
            value: self.rail_panel.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "bracketed_paste:".to_string(),
            value: self.bracketed_paste.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "paste_burst_detect:".to_string(),
            value: self.paste_burst_detection.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "mention_menu_limit:".to_string(),
            value: self.mention_menu_limit.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "mention_walk_depth:".to_string(),
            value: self.mention_walk_depth.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "mention_behavior:".to_string(),
            value: self.mention_menu_behavior.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "show_thinking:".to_string(),
            value: self.show_thinking.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "thinking_expanded:".to_string(),
            value: self.thinking_default_expanded.to_string(),
            label_width: 21,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "thinking_preview:".to_string(),
            value: self.thinking_preview_lines.to_string(),
            label_width: 21,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "thinking_highlight:".to_string(),
            value: self.thinking_highlight.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "help_expand_groups:".to_string(),
            value: self.help_expand_groups.to_string(),
            label_width: 21,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "pin_last_prompt:".to_string(),
            value: self.pin_last_prompt.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "contextual_tips:".to_string(),
            value: self.contextual_tips.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "show_tool_details:".to_string(),
            value: self.show_tool_details.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "inline_diffs:".to_string(),
            value: self.inline_diffs.to_string(),
            label_width: 19,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "inline_diff_external_paths:".to_string(),
            value: self.inline_diff_external_paths.to_string(),
            label_width: 27,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "locale:".to_string(),
            value: self.locale.to_string(),
            label_width: 19,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "theme:".to_string(),
            value: self.theme.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "background_color:".to_string(),
            value: self
                .background_color
                .as_deref()
                .unwrap_or("(default)")
                .to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "chrome_density:".to_string(),
            value: self.chrome_density.as_str().to_owned(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "composer_density:".to_string(),
            value: self.composer_density.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "composer_border:".to_string(),
            value: self.composer_border.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "composer_multiline_mode:".to_string(),
            value: self.composer_multiline_mode.to_string(),
            label_width: 25,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "history_suggestions:".to_string(),
            value: self.history_suggestions.to_string(),
            label_width: 25,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "composer_vim_mode:".to_string(),
            value: self.composer_vim_mode.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "transcript_spacing:".to_string(),
            value: self.transcript_spacing.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "status_indicator:".to_string(),
            value: self.status_indicator.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "synchronized_output:".to_string(),
            value: self.synchronized_output.to_string(),
            label_width: 21,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "workspace_follow_symlinks:".to_string(),
            value: self.workspace_follow_symlinks.to_string(),
            label_width: 27,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "default_mode:".to_string(),
            value: self.default_mode.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "context_panel:".to_string(),
            value: self.context_panel.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "cost_currency:".to_string(),
            value: self.cost_currency.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "max_history:".to_string(),
            value: self.max_input_history.to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "model defaults:".to_string(),
            value: "config.toml (use /config)".to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "reasoning_effort:".to_string(),
            value: self
                .reasoning_effort
                .as_deref()
                .unwrap_or("(config/default)")
                .to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "permission_posture:".to_string(),
            value: self
                .permission_posture
                .as_deref()
                .unwrap_or("(config/default)")
                .to_string(),
            label_width: 20,
        });
        rows.push(codewhale_command_contract::config::CommandSettingsRow {
            label: "sandbox_mode:".to_string(),
            value: format!(
                "{}  # filesystem scope (not approval)",
                self.sandbox_mode.as_deref().unwrap_or("(config/default)")
            ),
            label_width: 20,
        });
        // Provenance footer: which keys this load actually owns versus the
        // schema defaults, so `/settings` says what the user set. Session
        // marks only appear when the instance outlives a `set()` (the CLI
        // and editor transactions reload from disk).
        let mut user: Vec<&str> = Vec::new();
        let mut session: Vec<&str> = Vec::new();
        let mut keys: Vec<&str> = self.provenance.keys().map(String::as_str).collect();
        keys.sort_unstable();
        for key in keys {
            match self.provenance(key) {
                Layer::UserConfig => user.push(key),
                Layer::SessionOverride => session.push(key),
                Layer::ManagedPolicy | Layer::CliFlag | Layer::ProjectConfig | Layer::Default => {}
            }
        }
        codewhale_command_contract::config::CommandSettingsReport {
            rows,
            config_file: Self::path()
                .map_or_else(|_| "(unknown)".to_string(), |p| p.display().to_string()),
            from_settings: user.into_iter().map(str::to_string).collect(),
            session_overrides: session.into_iter().map(str::to_string).collect(),
        }
    }

    /// Toggle one exact provider/model pin without touching credentials or
    /// the provider's default route.
    pub fn toggle_pinned_model(&mut self, provider: &str, model: &str) -> bool {
        let provider = provider.trim();
        let model = model.trim();
        if provider.is_empty() || model.is_empty() || model.eq_ignore_ascii_case("auto") {
            return false;
        }
        if let Some(index) = self.pinned_models.iter().position(|pin| {
            pin.provider.eq_ignore_ascii_case(provider) && pin.model.eq_ignore_ascii_case(model)
        }) {
            self.pinned_models.remove(index);
            return false;
        }
        self.pinned_models.push(PinnedModel {
            provider: provider.to_string(),
            model: model.to_string(),
            label: None,
        });
        true
    }

    pub fn move_pinned_model(&mut self, provider: &str, model: &str, delta: isize) -> bool {
        let Some(index) = self.pinned_models.iter().position(|pin| {
            pin.provider.eq_ignore_ascii_case(provider) && pin.model.eq_ignore_ascii_case(model)
        }) else {
            return false;
        };
        let target = if delta.is_negative() {
            index.saturating_sub(delta.unsigned_abs())
        } else {
            index.saturating_add(delta as usize)
        };
        let target = target.min(self.pinned_models.len().saturating_sub(1));
        if target == index {
            return false;
        }
        let pin = self.pinned_models.remove(index);
        self.pinned_models.insert(target, pin);
        true
    }

    /// Resolved boolean for whether the renderer should wrap each frame in
    /// DEC mode 2026 synchronized output. `auto` and `on` enable; `off`
    /// disables. The `auto` → `off` flip for known-bad terminals happens
    /// earlier in [`Self::apply_env_overrides`]; this method only inspects
    /// the final state.
    #[must_use]
    pub fn synchronized_output_enabled(&self) -> bool {
        !self.synchronized_output.eq_ignore_ascii_case("off")
    }

    /// Runtime bracketed-paste mode after terminal-host quirks are applied.
    ///
    /// This deliberately does not mutate [`Settings::bracketed_paste`]:
    /// `apply_env_overrides()` can run before saving settings, and a legacy
    /// conhost runtime fallback must not permanently disable bracketed paste
    /// when the same config is later used in Windows Terminal or another
    /// modern terminal.
    #[must_use]
    pub fn effective_bracketed_paste(&self) -> bool {
        self.bracketed_paste && !detected_legacy_windows_console_host()
    }
}

fn resolve_settings_path_from_candidates(
    primary: Option<PathBuf>,
    legacy_home: Option<PathBuf>,
    legacy_config_dir: Option<PathBuf>,
) -> Result<PathBuf> {
    if let Some(path) = primary.as_ref()
        && path.exists()
    {
        return Ok(path.clone());
    }

    if let Some(path) = legacy_home
        && path.exists()
    {
        return Ok(path);
    }

    if let Some(path) = legacy_config_dir.as_ref()
        && path.exists()
    {
        return Ok(path.clone());
    }

    primary.or(legacy_config_dir).ok_or_else(|| {
        anyhow::anyhow!("Failed to resolve settings path: no config directory found.")
    })
}

/// Proof that the caller is inside the settings critical section.
///
/// Only [`with_settings_transaction`] can hand one out, so a `load`/`save` pair
/// on this type is by construction covered by both the process-wide mutex and
/// the cross-process file lock.
pub struct SettingsTransaction {
    path: PathBuf,
}

impl SettingsTransaction {
    /// Read the on-disk values inside the critical section.
    pub fn load(&self) -> Result<Settings> {
        Settings::load_persisted_locked()
    }

    /// Write the whole file inside the critical section.
    pub fn save(&self, settings: &Settings) -> Result<()> {
        settings.save_locked(&self.path)
    }
}

/// Run `operation` as one whole-file settings critical section.
///
/// Most callers want [`Settings::transact`]. Reach for this directly only when a
/// single logical change needs more than one save under one lock — the
/// Shift+Tab root-policy release is the motivating case: it commits the new
/// posture, unsets the shadowing root config key, and must restore the previous
/// posture if that unset fails. Splitting that into two `transact` calls would
/// let another writer observe (and rewrite over) the uncommitted middle state.
///
/// Two locks are taken, in this order, and both are held across disk I/O:
///
/// 1. A process-wide mutex keyed by the resolved settings path. It covers
///    writers that never share an object — a background startup-default drain
///    and a synchronous Shift+Tab permission write, the concrete pair that lost
///    `default_mode` / `permission_posture` against each other.
/// 2. An **advisory file lock on an adjacent `settings.toml.lock`**, following
///    the `codewhale_config::config_document` pattern. The process mutex says
///    nothing about a second Codewhale process (a second TUI, `codewhale exec`,
///    the runtime HTTP surface in another instance) doing its own
///    load/modify/save. Without a cross-process lock those two interleave and
///    the later save reverts the earlier one's field — last-save-wins across
///    processes, which is exactly the bug the in-process lock was added to
///    prevent in-process.
///
/// The lock file is only ever a lock: no settings content is written to it, so
/// a stale one carries nothing to lose.
///
/// There is exactly one permitted lock order for anything that touches
/// `settings.toml`, and every acquisition in the tree below obeys it:
///
/// ```text
/// StartupDefaultsWriter::write  →  settings process mutex  →  settings file lock  →  test env lock  →  test state-I/O lock
/// ```
///
/// Two consequences worth stating, because breaking either is a deadlock:
///
/// - A thread holding a transaction must never wait on
///   `StartupDefaultsWriter::write`. The queued-drain paths (`flush`,
///   `apply_blocking`) take `write` *first* and only then enter a transaction.
/// - Under `cfg(test)` path resolution enters the process-wide env barrier from
///   inside a transaction, so a background thread inside a transaction must be
///   enrolled in the sealing test's env scope (see `tui::startup_defaults`) or it
///   will park on a lock its own test holds.
///
/// Neither lock is re-entrant. `operation` must not call back into `transact`,
/// `Settings::save`, or this function.
pub fn with_settings_transaction<T>(
    operation: impl FnOnce(&SettingsTransaction) -> Result<T>,
) -> Result<T> {
    let path = Settings::path()?;
    let _process_guard = lock_settings_transaction(settings_transaction_mutex(&path));
    with_settings_file_lock(&path, || {
        operation(&SettingsTransaction { path: path.clone() })
    })
}

/// Hold an exclusive advisory lock on `<settings.toml>.lock` for `operation`.
///
/// The lock file is opened (not followed) with owner-only permissions and is
/// created if absent. Dropping the `fd_lock` guard — including on an unwind —
/// releases it, and the OS releases it if the process dies, so a crash cannot
/// wedge another Codewhale instance out of its settings.
fn with_settings_file_lock<T>(path: &Path, operation: impl FnOnce() -> Result<T>) -> Result<T> {
    use std::fs;

    let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) else {
        anyhow::bail!(
            "Failed to lock settings: {} has no parent directory",
            path.display()
        );
    };
    fs::create_dir_all(parent)
        .with_context(|| format!("Failed to create config directory {}", parent.display()))?;

    let mut lock_name = path
        .file_name()
        .context("Failed to lock settings: settings path has no file name")?
        .to_os_string();
    lock_name.push(".lock");
    let lock_path = parent.join(lock_name);
    reject_settings_lock_symlink(&lock_path)?;

    let mut options = fs::OpenOptions::new();
    options.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let lock_file = options
        .open(&lock_path)
        .with_context(|| format!("Failed to open settings lock at {}", lock_path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        lock_file
            .set_permissions(fs::Permissions::from_mode(0o600))
            .with_context(|| {
                format!("Failed to secure settings lock at {}", lock_path.display())
            })?;
    }
    if !lock_file
        .metadata()
        .with_context(|| format!("Failed to inspect settings lock at {}", lock_path.display()))?
        .file_type()
        .is_file()
    {
        anyhow::bail!(
            "Refusing a non-regular settings lock at {}",
            lock_path.display()
        );
    }

    let mut lock = fd_lock::RwLock::new(lock_file);
    let _guard = lock
        .write()
        .with_context(|| format!("Failed to acquire settings lock at {}", lock_path.display()))?;
    operation()
}

/// Refuse to lock through a symlink: a planted `settings.toml.lock -> …` would
/// otherwise let an attacker pick which file we create with our permissions.
fn reject_settings_lock_symlink(lock_path: &Path) -> Result<()> {
    match std::fs::symlink_metadata(lock_path) {
        Ok(metadata) if metadata.file_type().is_symlink() => anyhow::bail!(
            "Refusing a symlinked settings lock at {}",
            lock_path.display()
        ),
        Ok(_) | Err(_) => Ok(()),
    }
}

/// Replace `path` with `body` by writing an adjacent temporary file and
/// renaming it into place.
///
/// A direct `fs::write` truncates first, so any concurrent reader — another
/// Codewhale process, an editor, a `cat` — can observe a half-written file and
/// parse it as truncated TOML, silently losing every key past the tear. A
/// same-directory temp file plus the platform's replace primitive makes the
/// swap atomic for readers: they see either the whole previous file or the
/// whole new one.
///
/// The temp file inherits the existing file's permission bits when there is one
/// (so a user who tightened `settings.toml` keeps that), and is created
/// owner-only otherwise. `NamedTempFile` removes itself if anything below fails,
/// so a failed save leaves no debris and never damages the previous file.
fn atomically_replace_settings_file(path: &Path, body: &[u8]) -> Result<()> {
    atomically_replace_settings_file_with_dir_sync(
        path,
        body,
        codewhale_config::persistence::sync_parent_dir,
    )
}

fn sync_settings_dir_best_effort(dir: &Path, sync_dir: impl FnOnce(&Path) -> Result<()>) {
    if let Err(err) = sync_dir(dir) {
        tracing::warn!(
            dir = %dir.display(),
            error = %format!("{err:#}"),
            "failed to sync settings directory after write; new file is already in place"
        );
    }
}

fn atomically_replace_settings_file_with_dir_sync(
    path: &Path,
    body: &[u8],
    sync_dir: impl FnOnce(&Path) -> Result<()>,
) -> Result<()> {
    use std::io::Write as _;

    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut tmp = tempfile::Builder::new()
        .prefix(".settings-")
        .suffix(".tmp")
        .tempfile_in(dir)
        .with_context(|| format!("Failed to stage settings write in {}", dir.display()))?;
    tmp.write_all(body)
        .with_context(|| format!("Failed to write settings to {}", path.display()))?;
    tmp.flush()
        .with_context(|| format!("Failed to flush settings for {}", path.display()))?;
    tmp.as_file()
        .sync_all()
        .with_context(|| format!("Failed to sync settings for {}", path.display()))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(path)
            .map(|metadata| metadata.permissions().mode() & 0o777)
            .unwrap_or(0o600);
        tmp.as_file()
            .set_permissions(std::fs::Permissions::from_mode(mode))
            .with_context(|| format!("Failed to set permissions for {}", path.display()))?;
    }

    #[cfg(windows)]
    if path.exists() {
        // `tempfile::persist` uses MoveFileExW on Windows. Under concurrent
        // reads that can expose a partially replaced destination. ReplaceFileW
        // is the native existing-file replacement operation and also preserves
        // the destination's ACLs and attributes.
        let mut temporary = tmp.into_temp_path();
        match replace_existing_settings_file(path, &temporary) {
            Ok(()) => {
                // ReplaceFileW consumed the temporary pathname. Do not ask
                // TempPath to clean up that now-nonexistent source on drop.
                temporary.disable_cleanup(true);
                sync_settings_dir_best_effort(dir, sync_dir);
                return Ok(());
            }
            // A directory that refuses every rename — Codewhale's own home is
            // one of them on this machine — will refuse this call forever, so a
            // save that only ever replaces can never land. Rewrite in place
            // instead: not atomic, but a settings file that saves is worth more
            // than one that reports 1175 on every toggle.
            Err(error) if settings_replace_is_transient(&error) => {
                tracing::warn!(
                    path = %path.display(),
                    error = %error,
                    "settings replacement refused; rewriting the file in place"
                );
                temporary.disable_cleanup(true);
                drop(temporary);
                rewrite_settings_in_place(path, body)?;
                sync_settings_dir_best_effort(dir, sync_dir);
                return Ok(());
            }
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("Failed to write settings to {}", path.display()));
            }
        }
    }

    tmp.persist(path)
        .map_err(|error| error.error)
        .with_context(|| format!("Failed to write settings to {}", path.display()))?;
    sync_settings_dir_best_effort(dir, sync_dir);
    Ok(())
}

/// Last-resort delivery for `settings.toml`: rewrite it without a rename.
///
/// Deliberately not atomic — an interruption between truncate and the last byte
/// can leave a partial document — so it runs only after every replacing call
/// has been refused. `Settings::load_persisted` already tolerates a corrupt
/// document by falling back to defaults with `load_error` set, so the worst case
/// here is recoverable, while the alternative is a setting that never saves.
#[cfg(windows)]
fn rewrite_settings_in_place(path: &Path, body: &[u8]) -> Result<()> {
    use std::io::Write as _;

    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)
        .with_context(|| format!("Failed to open {} for an in-place write", path.display()))?;
    file.write_all(body)
        .with_context(|| format!("Failed to rewrite settings at {}", path.display()))?;
    file.sync_all()
        .with_context(|| format!("Failed to sync settings at {}", path.display()))?;
    Ok(())
}

/// How many times a refused replacement is attempted before the error surfaces.
#[cfg(windows)]
const SETTINGS_REPLACE_ATTEMPTS: u32 = 6;

/// Backoff step; attempt *n* sleeps `n * step`, so the last wait is 250ms and
/// the whole budget is 750ms. A `settings.toml` save is a user action (a mode
/// toggle, a `/config ... --save`), so it can afford to outlast a scanner or a
/// second instance holding the file for a moment; it cannot afford to hang.
#[cfg(windows)]
const SETTINGS_REPLACE_RETRY_STEP_MS: u64 = 50;

/// Whether a refused `ReplaceFileW` is worth retrying.
///
/// The destination being held open — by another Codewhale instance's reader, a
/// virus scanner, or an editor's preview pane — is momentary, and every code
/// below says exactly that: 5 `ERROR_ACCESS_DENIED`, 32
/// `ERROR_SHARING_VIOLATION`, 33 `ERROR_LOCK_VIOLATION` and 1175
/// `ERROR_UNABLE_TO_DELETE_FILE`, the one `ReplaceFileW` raises when it cannot
/// displace the destination it must delete first. A permission bit or a full
/// disk is not momentary and must surface at once.
#[cfg(windows)]
fn settings_replace_is_transient(error: &std::io::Error) -> bool {
    matches!(error.raw_os_error(), Some(5 | 32 | 33 | 1175))
}

#[cfg(windows)]
fn replace_existing_settings_file(path: &Path, replacement: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt as _;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_TEMPORARY, ReplaceFileW, SetFileAttributesW,
    };

    fn wide_path(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain(Some(0)).collect()
    }

    let path_wide = wide_path(path);
    let replacement_wide = wide_path(replacement);
    let mut attempt: u32 = 0;
    loop {
        // SAFETY: both paths are NUL-terminated and live; reserved params are null.
        let error = unsafe {
            // NamedTempFile marks its source with the temporary caching hint.
            // Clear it before publication, matching tempfile's persistence path.
            // A refusal here is about the *source*, so it is never retried: the
            // retry below exists to outlast a held *destination*.
            if SetFileAttributesW(replacement_wide.as_ptr(), FILE_ATTRIBUTE_NORMAL) == 0 {
                return Err(std::io::Error::last_os_error());
            }

            if ReplaceFileW(
                path_wide.as_ptr(),
                replacement_wide.as_ptr(),
                std::ptr::null(),
                0,
                std::ptr::null(),
                std::ptr::null(),
            ) != 0
            {
                return Ok(());
            }

            let error = std::io::Error::last_os_error();
            // Restore the hint so TempPath retains its normal cleanup behavior
            // when replacement fails and the source still exists.
            let _ = SetFileAttributesW(replacement_wide.as_ptr(), FILE_ATTRIBUTE_TEMPORARY);
            error
        };

        attempt += 1;
        if attempt >= SETTINGS_REPLACE_ATTEMPTS || !settings_replace_is_transient(&error) {
            return Err(error);
        }
        std::thread::sleep(std::time::Duration::from_millis(
            u64::from(attempt) * SETTINGS_REPLACE_RETRY_STEP_MS,
        ));
    }
}

/// Per-settings-path transaction mutexes.
///
/// Keyed by path rather than global because tests seal `HOME` onto their own
/// temp dirs: two sealed tests write different files and have no reason to
/// serialize against each other. Production has exactly one entry, so the
/// registry never grows; entries are intentionally `'static` (leaked once) so a
/// transaction can hold a plain `MutexGuard` without also pinning the registry
/// lock it came from.
fn settings_transaction_mutex(path: &Path) -> &'static std::sync::Mutex<()> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};

    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, &'static Mutex<()>>>> = OnceLock::new();
    let key = path.to_path_buf();
    let mut locks = LOCKS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mutex: &'static Mutex<()> = locks
        .entry(key)
        .or_insert_with(|| Box::leak(Box::new(Mutex::new(()))));
    drop(locks);
    mutex
}

/// Acquire a transaction lock.
///
/// The mutex protects ordering, not an invariant, so a panic inside one
/// transaction must not wedge settings persistence for the rest of the session:
/// a poisoned guard is recovered rather than propagated.
#[cfg(not(any(test, all(feature = "test-thread-scoped-state", debug_assertions))))]
fn lock_settings_transaction(
    mutex: &'static std::sync::Mutex<()>,
) -> std::sync::MutexGuard<'static, ()> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Test build of [`lock_settings_transaction`], with a watchdog.
///
/// Production blocks indefinitely, which is correct — the only thing ahead of it
/// is a bounded settings transaction. In a test binary an indefinite wait is
/// indistinguishable from a lock-order inversion, and a hung test job reports
/// nothing. This is not a synchronization device: every honest acquisition
/// succeeds on the first `try_lock` or shortly after. It exists so a regression
/// fails loudly instead of hanging CI.
///
/// The deadline is generous on purpose. A transaction still reads and writes
/// under `cfg(test)`'s state-I/O barrier, and the cross-process file lock can be
/// held by a deliberately slow child process in the cross-process regressions —
/// so the watchdog only has to be longer than the slowest honest transaction and
/// shorter than a CI job timeout, not tight.
#[cfg(any(test, all(feature = "test-thread-scoped-state", debug_assertions)))]
fn lock_settings_transaction(
    mutex: &'static std::sync::Mutex<()>,
) -> std::sync::MutexGuard<'static, ()> {
    use std::sync::TryLockError;

    const DEADLINE: std::time::Duration = std::time::Duration::from_secs(120);
    let deadline = std::time::Instant::now() + DEADLINE;
    loop {
        match mutex.try_lock() {
            Ok(guard) => return guard,
            Err(TryLockError::Poisoned(poisoned)) => return poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => {}
        }
        assert!(
            std::time::Instant::now() < deadline,
            "settings transaction lock was not released within {DEADLINE:?}. Some thread is \
             holding it across a load/modify/save that cannot finish — usually because it is \
             blocked on a lock this test already holds, or because a transaction was opened \
             re-entrantly. See Settings::transact."
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

fn settings_path_candidates() -> (Option<PathBuf>, Option<PathBuf>, Option<PathBuf>) {
    settings_path_candidates_for_scope(true)
}

fn settings_path_candidates_for_scope(
    include_config_override: bool,
) -> (Option<PathBuf>, Option<PathBuf>, Option<PathBuf>) {
    let from_environment = || {
        if include_config_override {
            settings_path_candidates_from_environment()
        } else {
            home_settings_path_candidates_from_environment()
        }
    };
    #[cfg(any(test, all(feature = "test-thread-scoped-state", debug_assertions)))]
    {
        let honor_guarded_environment =
            crate::test_support::guarded_environment_provides_state_paths();
        crate::test_support::with_test_env_lock(|| {
            // A project-path guard cannot authorize a reader that deliberately
            // ignores that path. Likewise, a guarded HOME must not expose an
            // ambient CODEWHALE_HOME that takes precedence over it.
            let home_is_guarded = || {
                let present = |var| std::env::var_os(var).is_some_and(|value| !value.is_empty());
                if present("CODEWHALE_HOME") {
                    crate::test_support::env_var_currently_guarded("CODEWHALE_HOME")
                } else {
                    ["HOME", "USERPROFILE"].iter().any(|var| {
                        crate::test_support::env_var_currently_guarded(var) && present(var)
                    })
                }
            };
            if honor_guarded_environment && (include_config_override || home_is_guarded()) {
                from_environment()
            } else {
                (
                    Some(crate::test_support::unsealed_test_state_root().join(SETTINGS_FILE_NAME)),
                    None,
                    None,
                )
            }
        })
    }

    #[cfg(not(any(test, all(feature = "test-thread-scoped-state", debug_assertions))))]
    from_environment()
}

fn settings_path_candidates_from_environment() -> (Option<PathBuf>, Option<PathBuf>, Option<PathBuf>)
{
    if let Some(path) = LAUNCH_CONFIG.get() {
        return settings_path_candidates_for_config(path);
    }
    if let Ok(Some(path)) = codewhale_paths::config_path_override() {
        return settings_path_candidates_for_config(&path);
    }
    home_settings_path_candidates_from_environment()
}

fn settings_path_candidates_for_config(
    config: &Path,
) -> (Option<PathBuf>, Option<PathBuf>, Option<PathBuf>) {
    if codewhale_config::config_path_is_workspace_scoped(config) {
        return home_settings_path_candidates_from_environment();
    }
    if config.file_name().is_some_and(|name| name == "config.toml") {
        let home = home_settings_path_candidates_from_environment();
        let path = config.with_file_name(SETTINGS_FILE_NAME);
        let matches = |candidate: &PathBuf| {
            let left = candidate.parent();
            let right = path.parent();
            left == right
                || left
                    .and_then(|p| p.canonicalize().ok())
                    .is_some_and(|p| Some(p) == right.and_then(|p| p.canonicalize().ok()))
        };
        if home.0.as_ref().is_some_and(matches) || home.1.as_ref().is_some_and(matches) {
            return home;
        }
        return (Some(path), None, None);
    }
    let path = config.file_name().map(|name| {
        let mut companion = name.to_os_string();
        companion.push(".settings.toml");
        config.with_file_name(companion)
    });
    (path, None, None)
}

fn home_settings_path_candidates_from_environment()
-> (Option<PathBuf>, Option<PathBuf>, Option<PathBuf>) {
    let primary = codewhale_config::codewhale_home()
        .ok()
        .map(|home| home.join(SETTINGS_FILE_NAME));
    if codewhale_config::codewhale_home_is_explicit() {
        return (primary, None, None);
    }
    let legacy_config_dir =
        dirs::config_dir().map(|dir| dir.join("deepseek").join(SETTINGS_FILE_NAME));

    (primary, None, legacy_config_dir)
}

fn migrate_settings_file_to_primary_if_needed(primary: &Path, active_read_path: &Path) {
    use std::io::Write as _;

    if primary == active_read_path || primary.exists() || !active_read_path.exists() {
        return;
    }

    let Some(parent) = primary.parent() else {
        return;
    };

    if let Err(err) = std::fs::create_dir_all(parent) {
        tracing::warn!(
            "failed to create settings migration directory {}: {err}",
            parent.display()
        );
        return;
    }

    let migration = (|| -> Result<()> {
        let body = std::fs::read(active_read_path).with_context(|| {
            format!(
                "Failed to read legacy settings from {}",
                active_read_path.display()
            )
        })?;
        let mut tmp = tempfile::Builder::new()
            .prefix(".settings-migration-")
            .suffix(".tmp")
            .tempfile_in(parent)
            .with_context(|| {
                format!("Failed to stage settings migration in {}", parent.display())
            })?;
        tmp.write_all(&body).with_context(|| {
            format!(
                "Failed to stage legacy settings from {}",
                active_read_path.display()
            )
        })?;
        tmp.flush()
            .context("Failed to flush staged settings migration")?;
        tmp.as_file()
            .sync_all()
            .context("Failed to sync staged settings migration")?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(active_read_path)
                .map(|metadata| metadata.permissions().mode() & 0o777)
                .unwrap_or(0o600);
            tmp.as_file()
                .set_permissions(std::fs::Permissions::from_mode(mode))
                .context("Failed to preserve legacy settings permissions")?;
        }

        match tmp.persist_noclobber(primary) {
            Ok(_) => Ok(()),
            Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
            Err(error) => Err(error.error).with_context(|| {
                format!(
                    "Failed to install migrated settings at {}",
                    primary.display()
                )
            }),
        }
    })();

    if let Err(err) = migration {
        tracing::warn!(
            "failed to migrate settings from {} to {}: {err}",
            active_read_path.display(),
            primary.display()
        );
    }
}

fn normalize_permission_posture(value: &str) -> Option<String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "ask" | "suggest" | "on-request" | "untrusted" => Some("ask".to_string()),
        "accept-edits" | "accept_edits" | "acceptedits" | "edits" => {
            Some("accept-edits".to_string())
        }
        "auto" | "auto-review" | "auto_review" => Some("auto-review".to_string()),
        "full" | "full-access" | "full_access" | "bypass" => Some("full-access".to_string()),
        _ => None,
    }
}

/// Normalize filesystem sandbox mode. Distinct from permission posture.
fn normalize_sandbox_mode(value: &str) -> Option<String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "read-only" | "readonly" | "read_only" | "ro" => Some("read-only".to_string()),
        "workspace-write" | "workspace_write" | "workspace" | "workspace-only" => {
            Some("workspace-write".to_string())
        }
        "danger-full-access" | "danger_full_access" | "full-fs" | "full_filesystem"
        | "filesystem-full" => Some("danger-full-access".to_string()),
        "external-sandbox" | "external_sandbox" | "opensandbox" | "external" => {
            Some("external-sandbox".to_string())
        }
        _ => None,
    }
}

fn normalize_reasoning_effort_setting(value: &str) -> Result<Option<String>> {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || matches!(
            trimmed.to_ascii_lowercase().as_str(),
            "default" | "(default)" | "config" | "configured" | "unset"
        )
    {
        return Ok(None);
    }

    codewhale_config::settings_schema::canonical_reasoning_effort(trimmed)
        .map(|effort| Some(effort.to_string()))
        .map_err(|err| anyhow::anyhow!("Failed to update setting: {err}"))
}

/// Parse a boolean value from various formats
pub(crate) fn parse_bool(value: &str) -> Result<bool> {
    match value.to_lowercase().as_str() {
        "on" | "true" | "yes" | "1" | "enabled" => Ok(true),
        "off" | "false" | "no" | "0" | "disabled" => Ok(false),
        _ => {
            anyhow::bail!("Failed to parse boolean '{value}': expected on/off, true/false, yes/no.")
        }
    }
}

fn default_thinking_preview_lines() -> usize {
    2
}

fn default_true() -> bool {
    true
}

fn parse_usize_setting(key: &str, value: &str) -> Result<usize> {
    value.trim().parse::<usize>().map_err(|_| {
        anyhow::anyhow!(
            "Failed to update setting: invalid {key} '{value}'. Expected 0 or a positive integer."
        )
    })
}

fn parse_u16_range(key: &str, value: &str, min: u16, max: u16) -> Result<u16> {
    let parsed = value
        .trim()
        .parse::<u16>()
        .map_err(|_| anyhow::anyhow!("Invalid {key} '{value}': expected {min}-{max}"))?;
    if !(min..=max).contains(&parsed) {
        anyhow::bail!("Invalid {key} '{value}': expected {min}-{max}");
    }
    Ok(parsed)
}

fn parse_percent_setting(key: &str, value: &str) -> Result<f64> {
    let trimmed = value.trim().trim_end_matches('%').trim();
    let percent = trimmed.parse::<f64>().map_err(|_| {
        anyhow::anyhow!(
            "Failed to update setting: invalid {key} '{value}'. Expected a number from 10 to 100."
        )
    })?;
    if !(f64::from(COMPACT_THRESHOLD_MIN)..=f64::from(COMPACT_THRESHOLD_MAX)).contains(&percent) {
        anyhow::bail!(
            "Failed to update setting: invalid {key} '{value}'. Expected a number from 10 to 100."
        );
    }
    Ok(percent)
}

fn normalize_mention_menu_behavior(value: &str) -> Result<String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "fuzzy" | "default" => Ok("fuzzy".to_string()),
        "browser" | "browse" | "file-browser" | "file_browser" => Ok("browser".to_string()),
        _ => {
            anyhow::bail!(
                "Failed to update setting: invalid mention_menu_behavior '{value}'. Expected: fuzzy, browser."
            )
        }
    }
}

fn normalize_mode(value: &str) -> &str {
    match value.trim().to_ascii_lowercase().as_str() {
        "edit" => "agent",
        "normal" => "agent",
        "agent" | "act" | "work" => "agent",
        "plan" => "plan",
        // Operate was retired as a mode; its spellings still parse, as Work.
        "operate" | "operation" | "ops" => "agent",
        // yolo was mode+permission; keep mode as Act and migrate posture on load.
        "yolo" => "agent",
        _ => value,
    }
}

fn normalize_composer_density(value: &str) -> &str {
    match value.trim().to_ascii_lowercase().as_str() {
        "compact" | "tight" => "compact",
        "comfortable" | "default" | "normal" => "comfortable",
        "spacious" | "loose" => "spacious",
        _ => value,
    }
}

fn normalize_transcript_spacing(value: &str) -> &str {
    match value.trim().to_ascii_lowercase().as_str() {
        "compact" | "tight" => "compact",
        "comfortable" | "default" | "normal" => "spacious",
        "spacious" | "loose" => "spacious",
        _ => value,
    }
}

fn normalize_tool_collapse_mode(value: &str) -> &str {
    match value.trim().to_ascii_lowercase().as_str() {
        "compact" | "collapsed" | "collapse" | "default" | "on" | "true" => "compact",
        "expanded" | "expand" | "off" | "none" | "false" => "expanded",
        "calm" | "calm_mode" | "calm-mode" | "calm_only" | "calm-only" => "calm",
        _ => value,
    }
}

/// Normalize the `status_indicator` header chip setting. Accepts the
/// canonical names plus common aliases ("none"/"hidden" → "off",
/// "dot" → "dots"). Unknown values fall through unchanged so the parser
/// in `update_setting` can surface a clear error.
fn normalize_status_indicator(value: &str) -> &str {
    match value.trim().to_ascii_lowercase().as_str() {
        "cw" | "mark" | "text" => "cw",
        // The whale emoji header chip is retired (2026-07-23): persisted
        // opt-ins migrate to the typographic mark on load.
        "whale" | "🐳" | "🐋" => "cw",
        "dots" | "dot" => "dots",
        "off" | "none" | "hidden" | "false" => "off",
        _ => value,
    }
}

/// Normalize the `synchronized_output` setting. Accepts the canonical
/// `"auto"` / `"on"` / `"off"` plus the usual truthy/falsey spellings.
/// Unknown values fall through unchanged so the parser in `set` can
/// surface a clear error.
fn normalize_synchronized_output(value: &str) -> &str {
    match value.trim().to_ascii_lowercase().as_str() {
        "auto" | "default" => "auto",
        "on" | "true" | "yes" | "1" | "enabled" => "on",
        "off" | "false" | "no" | "0" | "disabled" => "off",
        _ => value,
    }
}

fn normalize_settings_theme(value: &str) -> String {
    // Unknown persisted selectors fall back to the same fresh-install default.
    // Valid saved choices, including Shoreline, remain unchanged.
    normalize_theme_setting(value).unwrap_or_else(|_| DEFAULT_TUI_THEME.to_string())
}

/// Returns `true` when the active terminal is Ptyxis (the new default
/// terminal on Ubuntu 26.04). Used by [`Settings::apply_env_overrides`]
/// to flip `synchronized_output` from `auto` to `off` so DEC mode 2026
/// flicker on Ptyxis 50.x + VTE 0.84.x stops at the source.
///
/// We deliberately keep this narrow:
///
/// - `TERM_PROGRAM` matches `ptyxis` case-insensitively (the value
///   Ptyxis sets when it forwards a process-launch context).
/// - `PTYXIS_VERSION` is set to any non-empty value (the binary's
///   own version probe, present whether or not `TERM_PROGRAM` made it
///   into the child environment).
///
/// Either signal is sufficient. We do *not* trigger on `VTE_VERSION`
/// alone because gnome-terminal 3.58 ships with the same VTE 0.84.x
/// and renders cleanly — broadening the heuristic would regress every
/// gnome-terminal user.
pub fn detected_ptyxis_terminal() -> bool {
    if let Ok(program) = std::env::var("TERM_PROGRAM")
        && program.trim().to_ascii_lowercase().contains("ptyxis")
    {
        return true;
    }
    matches!(std::env::var("PTYXIS_VERSION"), Ok(v) if !v.trim().is_empty())
}

/// Returns `true` for the unmarked Windows console-host path used by plain
/// PowerShell / cmd.exe. Modern Windows terminals set at least one marker that
/// lets us keep the richer rendering path.
pub fn detected_legacy_windows_console_host() -> bool {
    cfg!(windows)
        && legacy_windows_console_host_env([
            std::env::var_os("WT_SESSION").as_deref(),
            std::env::var_os("ConEmuPID").as_deref(),
            std::env::var_os("TERM_PROGRAM").as_deref(),
            std::env::var_os("WEZTERM_EXECUTABLE").as_deref(),
            std::env::var_os("WEZTERM_PANE").as_deref(),
            std::env::var_os("ALACRITTY_WINDOW_ID").as_deref(),
            std::env::var_os("ANSICON").as_deref(),
            std::env::var_os("TERM").as_deref(),
        ])
}

fn legacy_windows_console_host_env(markers: [Option<&std::ffi::OsStr>; 8]) -> bool {
    fn has_value(value: Option<&std::ffi::OsStr>) -> bool {
        value.is_some_and(|v| !v.is_empty())
    }

    markers.into_iter().all(|value| !has_value(value))
}

fn normalize_optional_background_color(value: Option<&str>) -> Option<String> {
    value.and_then(|raw| normalize_background_color_setting(raw).ok().flatten())
}

fn normalize_background_color_setting(value: &str) -> Result<Option<String>> {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || matches!(
            trimmed.to_ascii_lowercase().as_str(),
            "default" | "none" | "reset" | "off"
        )
    {
        return Ok(None);
    }

    normalize_hex_rgb_color(trimmed).map(Some).ok_or_else(|| {
        anyhow::anyhow!(
            "Failed to update setting: invalid background_color '{value}'. Expected #RRGGBB, RRGGBB, or default."
        )
    })
}

fn normalize_sidebar_focus(value: &str) -> &str {
    match value.trim().to_ascii_lowercase().as_str() {
        "pinned" | "visible" | "show" | "on" | "work" | "plan" | "todos" => "pinned",
        "tasks" | "activity" | "live" | "running" => "tasks",
        "agents" | "subagents" | "sub-agents" => "agents",
        "context" => "context",
        "sessions" | "sessions_rail" | "session_history" => "sessions",
        "hidden" | "hide" | "closed" | "off" | "none" => "hidden",
        _ => "auto",
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// Resolve an environment variable as a boolean. Recognises the
/// common truthy spellings (`1`, `true`, `yes`, `on`) case-
/// insensitively. Used by [`Settings::apply_env_overrides`] for
/// platform a11y signals like `NO_ANIMATIONS`.
fn env_truthy(name: &str) -> bool {
    match std::env::var(name) {
        Ok(v) => matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        ),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests;
