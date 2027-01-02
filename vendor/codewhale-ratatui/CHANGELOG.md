# Changelog

## Unreleased

- Added the pier (`Pier`, `PierState`, `PierView`, `PierFacts`), the place Codewhale works in. The box you type in is a pier, and the whale waits in the water with its head out. Send something and it dives, you go down with it, and its lights become the work. The water gets darker as the context fills. When room is made, the whale comes up beside the words to breathe and the water starts clear again. The host says what is true once a frame and paints its words; the pier pours the water under them and never moves, covers or removes one. It needs about a millisecond for a frame of 120 by 36 and asks for no redraws in reduced or still motion. Try `cargo run --release --example pier`, or add `-- --tour`.
- Added `LivingWhale` and `WhalePose`: the logo on the desktop's own spine and outline (`src/whale_outline.rs`, from `codewhale-design`). At rest it is exactly the mark. It breathes, stretches, swims and turns, and it cannot be posed as a thin fish. `WorkShape` uncurls the same way as it turns into the work, and `WorkShape::resting` is the whale with nothing to do.
- Added `SeaLife`: who lives in the water at each depth. A school, kelp and bubbles near the surface, jellyfish and another whale lower down, and little lamps in the dark. It fades out near words.
- Added the parts of a quiet conversation: `YourMessage`, `WorkLine` (everything a turn did, as one line that opens into its `Step`s), `LiveLine` (the one line about what is being done now) and `ScrollBack` (where you are, and the way back down). `arrive`, `surfacing` and `freshen` light words that are new.
- Added `MessageBox`, the edge of the pier: a cursor, how much may happen without asking, and what the keys do now. Hosts with their own editor paint it into the room `MessageBox::draw` returns.
- Added a bar that starts on top and moves to any edge (`Bar`, `BarState`, `BarPreview`), with the nine workbar panels as live icons from `codewhale-design/icons` (`DockIcon`). In a side column it shows the logo and the name, your conversations, and the tools by name with their numbers. The water says how full the context is.
- Added `Bar::strip_brand` to leave the whole top row to conversations and controls.
- Added `Bar::compact`, one row with short titles, named controls (`BarWords::new_short`, `BarWords::more`) and hover help for tabs. `BarFact::steady` keeps a reading such as the context percentage on a narrow bar, and `BarFact::longer` gives fuller ways to say it where there is room. `Bar::beyond` counts conversations the host has but did not pass.
- Added `Table` with names that lead to pages, sorting, and `Table::by`, which gathers rows by one column and says each name once: a provider's models by who made them, or a maker's by who runs them. `Crumbs`, `Shelf` and `Logo` go with it. The kit carries no third-party logos; the host decides which may be shown.
- Added underwater light (`Sea`, `LightField`, `Look`, `Glass`, `Beam`, `Tide`), the whale's `Coat` in the desktop's seven inks, `WhaleMark`, `Lockup` and `WorkShape`, and the `Deep` and `Shallows` themes. `Deep` is the Blue Stage navy. Every other theme gets the same sea in its own hue, as light and as dark at every depth. Light always comes from above, wherever the bar is.
- `Deep` and `Shallows` use quiet greys for their grounds in 256 colors (`color::ground_to_ansi256`), where the nearest navy is a bold blue. The other themes keep the colors they had.
- Planes worked out for a theme without its own (`Theme::plane`) carry that theme's accent at the same brightness, so the bar and the message box are its water and not a grey step. `Underwater` takes the blue of the logo.
- Added terminal pictures (`Picture`, `PictureShelf`) for icons, logos and the Codewhale logo (`PictureShelf::whale`), with plain-character fallbacks. No new runtime dependencies. Try `cargo run --example sea -- --kitty`.

- Added a clock-sampled whale arrival for terminal identities. It poses an existing Braille mark at dot resolution, carries light along the exposed silhouette, and lands on the original poster after 1.44 seconds.

- Optical craft & perceptual light engine for `0.2.2`:
  - Perceptual OKLab color engine (`color::mix_oklab`, `color::oklab_ramp`, `color::specular_lift`, `color::depth_shade`, `color::shadow_blend`, `color::contrast_safe_oklab_mix`, `color::tint_keeping_luminance_oklab`, `color::bevel_chip_colors`, `color::paint_sculpted_border_colors`, `color::paint_translucent_shadow`) and `Ombre::perceptual(true)`.
  - Volumetric ocean sun-shafts and OKLab depth curves (`OceanRamp::color_at_context_oklab`, `OceanRamp::color_at_phase_context_oklab`, `OceanColumn::oklab_depth`, `OceanColumn::apply_volumetric_caustics`, `ocean::ocean_volumetric_caustic`), strictly preserving WCAG contrast floors and `Reduced`/`Still` motion rest states.
  - Sculpted elevated surfaces & micro-beveled pills (`paint_specular_border`, `paint_drop_shadow`, `Panel::specular`, `Panel::shadow`, `Dialog::specular`, `Dialog::shadow`, `MicroBadge`) with true translucent buffer-blended half-block drop shadows and `▐`/`▌` monospace bevels.
  - Sub-pixel data & motion instruments: eighth-cell `SegmentedMeter` & `MeterSegment` (with live threshold ticks, OKLab pressure gradient ribbon, specular frontier glow, and legend), translucent OKLab gradient area fill on `DataTrend::area_fill` / `DataSparkline::area_fill` / `DataDisplayView::area_fill`, dual-harmonic luminous border shimmer (`border_shimmer_strength`, `paint_border_shimmer`), perceptual OKLab working glow (`activity_sweep_ink_oklab`, `paint_working_glow_oklab`), and `examples/craft.rs`.
- Align `codewhale-ratatui` with Desktop Waves 6–11 and Codewhale design tokens `5.5.0`:
  - Foundations & primitives: sync `TuiPalette::Whale` and `TuiPalette::WhaleLight` to Design `5.5.0` Obsidian/Porcelain RGBs (preserving terminal-owned grounds and all 14 community themes), add charter `glyphs::MINUS` (`−` → `-`), `State::{Blocked, Resting, Asleep}` (`Ttl::UntilSeen` for `Blocked`), `StatusMark::detail`, 6 v5.5.0 ADE `Icon` variants (`Bolt`, `Cpu`, `Layers`, `Orbit`, `Radar`, `Sparkle`), `Depth::Tonal` / `Panel::tonal()`, Wave 9 `Toast` presets (`success`/`attention`/`error`/`timed_error`/`info`, `TOAST_ERROR_SECONDS = 8`, `Toast::action`), and 4 new Desktop-parity primitives (`Notice`, `Skeleton`, `Count`, `ChecksMark`), plus saturating subtraction in `List::paint`.
  - Composer, transcript, review & workspace parity: add Title Case `PostureBar` constructors, `.thinking` slot & `MetricKind::Thinking`, `right.ink` preservation, `PendingCardContext::pasted_text` / `ContextPreviewItem::pasted_text` / `native_composer_paste_chip` / `NativeComposer::attachments`, `CodeBlock::docked_header`, `ToolCard::diff_outcome` & `ToolCard::path_subject`, `TurnSummary`, `ArtifactChip` / `ArtifactChipRow`, `ApprovalSubject::path` & `ApprovalCard::diff_preview` & `ApprovalChoice::allow_session`, `NeedsAttentionPill` & `AttentionQueue::next_index`, `VerificationSpinner::detail`, narrow-safe `DockTabs` active-tab retention, semantic `Workbar` prefix styling & `TaskProgressHeader`, `DiffScope` / `DiffReviewFile` / `next_unviewed` / `DiffReviewHeader`, `PaneHeader::count`, `SettingsRail` / `section_match_counts` / `SettingRow::show_default_apply`, `PickerTabs::counts` / `Picker::show_clear_hint`, `SubagentUsage` `format_cost` alignment, `SessionGroupHeader`, and `SubagentViewWords::unified`.
- Add `WorkbarPanel::Terminal` between Jobs and Files, matching the Engine's vendored work dock; the gallery and studio show host-supplied terminal rows, and the snapshots, README boards and studio animations are regenerated.
- Upgrade to Codewhale design tokens `5.5.0` (Obsidian/Porcelain palette and 6 ADE vector icons): sync `vendor/codewhale-design`, regenerate `src/roles.rs` (keeping derived `Role::Hint` at least 1.1:1 above `Role::Dim` on Obsidian's darker `Hover` ground and recording the 256-color Porcelain `Sidebar`/`Background`/`Surface` collapse), and refresh Insta snapshots, 145 README gallery boards, and 10 README animations.
- Mirror generic Engine `0.2.1` adaptations upstream: narrow-terminal `PostureBar` turn clock shedding after hints and counts without being covered by the right notice, `MetricKind::Update` with hover styling, `NativeComposerFrame` bounded non-ASCII wrapping (`native_composer_source_row_count`, `source_plan`, `input_rows_budget`, `plan_with_source`), public `NativeComposerPlan::paint` and full available height without an open menu, `motion` activity sweep helpers (`ACTIVITY_SWEEP_TRAVEL`, `ACTIVITY_SWEEP_PEAK`, `activity_sweep_strength`, `activity_sweep_ink`), and `WorkflowRun` `total: u64`. Bump crate version from `0.1.0` to `0.2.2` so upstream stays ahead of the Engine-published `0.2.1` on crates.io.

- The habitat now implements the whole Codewhale ocean for the Engine's Underwater field. New `Shoal` (a far shoal of minnows), `MarineSnow` (single braille motes drifting down) and `DistantWhale` (a small whale crossing the deep every few minutes, first about twelve seconds in) join `FishSchool`, `Jellyfish` and `BubbleField`, with `Habitat::shoal`, `snow` and `whale` switches. Every creature now lifts a low, quantised glow out of the water it sits on (`ink` and `presence` builders on each part) on truecolor themes with known grounds, so a frame changes only the cells a creature moves through; the school is slower with tail poses that step with travel, there are six fish at most and one to three bubble streams, the jellyfish pulses in eight poses and visits about a third of the time, it stays away while the whale passes unless held open, and every creature keeps one row and two columns clear of text (including wide graphemes). Adds `color::glow_over`. README boards, the habitat animation and the studio animations are regenerated.

- Upgrade to Codewhale design tokens 5.4.0 (CURRENT_DECISIONS §226, §228.5): add `Role::Subagent` and `Role::LivePeak` (`Role::COUNT` 19 to 21), resolve the light 256-color `Hover`/`Background` index-255 collision, make `Role::ansi16(appearance)` appearance-aware (`LightBlue`/`LightCyan`/`LightYellow`/`LightRed` on Dark, `Blue`/`Cyan`/`Yellow`/`Red` on Light/Unknown), and update `paint_working_glow` to use the `5.4.0` raised-cosine sweep tokens (`9`-cell half-width, `0.78` strength, `1800ms` active / `600ms` rest).

- The Ocean column's waiting, approval and failure tints now ease off near the
  surface where they would push `Hint` below 4.5:1 or `Dim` below 3:1; deeper
  rows keep the full warm tint. The README boards and animations are
  regenerated for the current tokens.
- Data displays stay honest at the edges. `data_number` no longer prints a
  small value as `0` or `-0` (`0.0042`, `4.2e-7`) and rounds across a unit
  (`999950` is `1M`, with a `T` tier). A `DataTrend` with more points than
  dot columns draws each column from its lowest to its highest value, so a
  spike is never dropped. A `DataBars` value above zero always draws at least
  an eighth of a cell, and a narrow row cuts the label before the value.
- Add data displays: `DataSparkline`, `DataBars` and `DataTrend` (a braille
  line chart). The words carry every value; the ink draws in from a caller
  progress (`MotionStep::drawn`) and is at its end state under reduced or
  still motion. Bars glide from their previous values.
- Add `DataDisplay`, the same displays as JSON an agent can send:
  `DataDisplay::from_json` validates it (finite numbers, at most 1024 points
  or 24 bars, labels up to 120 characters), `describe` says the same facts as
  plain text, and `DATA_DISPLAY_SCHEMA` is its tool schema. Try
  `cargo run --example data`.
- Move to Codewhale design tokens 2.3.0. `Primary` is now the neutral ink of
  filled actions and switches; a new `Accent` role carries the one quiet blue
  for links, focus and selection (what 1.x called `primary`), so components
  that drew links or focus in `Primary` now use `Accent`. The diff tints come
  from the tokens' `diff_add` / `diff_remove`; `ocean_depth` has no role.
  `Role::COUNT` is 19. The 16 named TUI palettes give `Primary` and `Accent`
  the same blue, so a host on a named palette sees no colour change.
  `ansi16` maps `Accent` to `Blue`. Snapshots, README boards and animations
  are regenerated.
- Keep `DotWhale` dense in large panes. Its scale is capped at 32 braille dots
  (about four lit dots per cell, as at 80x18), and the whale and caption are
  centred together. Each cell takes the colour and alpha of its strongest dot
  instead of an alpha-weighted mean. Hollow (unobserved) frames use
  the theme's `Muted` ink instead of `DIM`.
- `Sprite` scales by one integer factor (n, or 1/n) on both axes, with the
  same rounding for width and rows. Every source pixel stays whole. A sprite
  that is slightly too large for its area now shrinks by a whole factor.
- `PetMode::style` and `PetMode::cove` reach the `WhalePet` fallback, so a
  host can force the Braille whale or drop the translucent cove. A forced
  Braille whale is scheduled at the Terminal cadence.
- Known limits: `DotWhale` does not grow past the cap, so a large pane shows a
  whale of the same size with more space around it. Both painters still assume
  a 1:2 cell aspect. On profiles without colour, `Muted` falls back to `DIM`.
- Add private vulnerability reporting guidance and contributor setup/check
  instructions; include both guides in the source package.
- Feature the animated whale and full pet view in the README and catalogue,
  with five gallery entries and the current dark/light activity previews.
- Simplify the native showcase: concise conversation, sparse ambient life,
  muted metrics and optional workflow progress, with the original workbar
  given room for its rows.
- Present a still native preview first and organize every dark/light component
  preview into named collections, with animations available on demand.
- Reduce gallery framing and use native terminal palette colors around the
  unchanged Ratatui buffers.

- Render themed components by reference, and use `Themed::new` with a
  heterogeneous collection of `dyn Paint` components.
- Render lists and pickers with Ratatui's `StatefulWidget`, persisting the
  viewport's scroll offset in application-owned state.
- Keep backend selection with the consuming application; interactive examples
  enable Crossterm separately from the library dependency.
- Add a small native starter app, a standalone consumer check, rendering
  benchmarks, public documentation/package gates and Windows test coverage.
- Fix incremental Unicode editing and grapheme cursor boundaries after
  deletion.
- Keep modified navigation/activation keys with the host and prevent held-key
  repeats from submitting, choosing, cancelling or toggling input controls.
- Reuse contrast calculations within native ocean text runs while preserving
  each cell's original color and contrast policy.
- Enable the previously exempt whale bounds check now that its renderer clips.
- Limit source packages to library sources, examples, documentation and
  required native assets.

## 0.1.0 development baseline

- Native Codewhale workbar, composer, footer, conversation, instrument surfaces
  and session list; 16 source palettes and the Underwater ocean column.
- Input, navigation, decisions, results, motion and marine-life components,
  plus optional workspace compositions and additional ombrés.
- Source view guide, 195-entry gallery across nine terminal profiles, and
  generated dark/light README previews and animations.

This version has not been published to a package registry.
