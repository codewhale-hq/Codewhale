import { MIN_CELL_REPORTS } from "./suppress";
import type { Confidence, Descriptor, Source } from "./types";

const DEVICE = "A device is one Codewhale home directory holding a local ledger. It is not a person or an account: one person with two machines counts twice, and a temporary home counts as a new device.";
const LATE = "Reports can arrive up to 7 days late, so the most recent 7 days can still rise.";
const OPT_OUT = "Opted-out installs, offline devices and clients older than schema 7 are not included.";
const LOST = "A day whose report stays undelivered for more than 7 days is dropped on the device and is missing here.";
const ROTATING = "Counts distinct rotating anonymous ids, not people. One person can hold several ids, ids rotate every 90 days, and every temporary home mints a new one.";
const SAMPLED = "Analytics Engine samples rows at write time. Distinct-id counts are taken from the stored rows and are a lower bound; volumes are estimated with sample weights.";
const RECEIPT = "Dated by when the batch was received, not when the activity happened.";
const COUNTER_CELLS = `A breakdown cell built from fewer than ${MIN_CELL_REPORTS} reports is suppressed. For counter sums the report count is the number of contributing events, kept beside the counters.`;
const EVENT_COUNTS = "Counts events, not devices. Ratios describe events per window opened and are not a person-level conversion.";
const SELF_SELECTED = "Answers come from people who chose to respond. They are not a representative sample.";
const UPGRADING = "On a pre-existing home, a track first active within 31 days of ledger creation stays outside retention cohorts. A track first active later can enter a cohort.";
const CLUSTERED = "Turns from the same device are not independent, so the test overstates certainty. Treat a verdict as a prompt to look, not as proof.";

const FORGEABLE = "The collector accepts reports without authentication, so well-formed fake batches can inflate or distort these totals. The telemetry trust checklist watches the size of the totals store for that.";

function d(id: string, label: string, unit: string, source: Source, confidence: Confidence, definition: string, caveats: string[]): Descriptor {
  return { id, label, definition, unit, source, confidence, caveats: source === "exact" ? [...caveats, FORGEABLE] : caveats };
}

export const CATALOG: Descriptor[] = [
  d("engaged_devices_daily", "Engaged devices per day", "devices", "exact", "high",
    "Devices that submitted at least one top-level turn in an interactive run on that UTC day. Sum of activity_gap over every gap value for the home scope, engaged level, interactive class.",
    [DEVICE, LATE, OPT_OUT, LOST]),
  d("engaged_devices_7d", "Engaged devices, 7 days", "devices", "exact", "high",
    "Devices with at least one engaged interactive day in the 7 UTC days ending on the day shown. Each device is counted once, on its first engaged day inside the window: reports marked new, plus reports whose gap reaches back before the window start.",
    [DEVICE, LATE, OPT_OUT, LOST]),
  d("engaged_devices_28d", "Engaged devices, 28 days", "devices", "exact", "high",
    "Devices with at least one engaged interactive day in the 28 UTC days ending on the day shown, each counted once on its first engaged day inside the window. Used as the monthly figure because every weekday appears four times.",
    [DEVICE, LATE, OPT_OUT, LOST]),
  d("engaged_devices_30d", "Engaged devices, 30 days", "devices", "exact", "high",
    "Devices with at least one engaged interactive day in the 30 UTC days ending on the day shown, each counted once on its first engaged day inside the window.",
    [DEVICE, LATE, OPT_OUT, LOST]),
  d("launch_devices_daily", "Devices that launched per day", "devices", "exact", "high",
    "Devices that started Codewhale in an interactive run on that UTC day, whether or not a turn was submitted. Home scope, launch level, interactive class.",
    [DEVICE, LATE, OPT_OUT, LOST]),
  d("new_devices", "New devices", "devices", "exact", "high",
    "Devices whose first engaged interactive day on their ledger fell in the period. Sum of activity_gap rows marked new.",
    [DEVICE, "A device that already had Codewhale telemetry state when schema 7 arrived is not counted as new, unless its first engaged day comes more than 31 days after it first reported.", "A reinstall into a fresh home counts as new again.", LATE, OPT_OUT]),
  d("returning_devices", "Returning devices, 28 days", "devices", "derived", "high",
    "Devices engaged in the 28 days ending on the day shown whose first engaged day was before that window: 28-day engaged devices minus devices new inside the window.",
    [DEVICE, "On a pre-existing home, an engaged track first marked within 31 days of ledger creation counts as returning from its first report.", LATE]),
  d("stickiness", "Stickiness", "ratio", "derived", "high",
    "Mean daily engaged devices over the 28 days ending on the last complete day, divided by the 28-day engaged devices for the same window. 1.0 would mean every device was engaged every day.",
    [DEVICE, LATE]),
  d("retention_day_n", "Day-N retention", "share of cohort", "exact", "high",
    "For devices whose first engaged interactive day was day C, the share engaged again exactly N days later: activity_age equal to N on day C+N divided by activity_age equal to 0 on day C. Pooled figures add the numerators and the cohort sizes of every cohort day whose day C+N has fully elapsed.",
    [DEVICE, "This is engaged-on-that-exact-day retention, not engaged-on-or-after.", "A cohort is reported for day N only after day C+N has ended in UTC.", UPGRADING, LATE, LOST, `Cohort rows built from fewer than ${MIN_CELL_REPORTS} devices are suppressed.`]),
  d("first_week_return", "Returned within the first week", "share of cohort", "exact", "high",
    "Share of a cohort whose second engaged day ever fell 1 to 7 days after the first: activity_first_return for n in 1..7 on day C+n, divided by the cohort size on day C. Only cohorts whose day C+7 has elapsed are included.",
    [DEVICE, UPGRADING, LATE, LOST]),
  d("activation_funnel", "Activation funnel", "devices", "exact", "medium",
    "Devices on a fresh ledger that reached each stage in the period: first launch, model ready, first turn submitted, first successful turn. Each stage is reported once per ledger and run class. The step rate divides a stage by the stage before it.",
    [DEVICE, "Stages are counted on the day they were reached. A device can launch in one period and succeed in the next, so step rates over short periods are approximate.", "Devices that had Codewhale state before schema 7 never report activation.", "The optional model-ready stage is shown separately. The step rates compare first launch, first turn submitted and first successful turn."]),
  d("activation_elapsed", "Time to reach a stage", "devices", "exact", "medium",
    "Devices reaching the stage, by time since their first launch in that run class, in five fixed bands.",
    [DEVICE, "Bands are fixed on the device; no exact time is collected.", `A band with fewer than ${MIN_CELL_REPORTS} devices is suppressed.`]),
  d("activation_failed_before", "Failed turns before the first success", "devices", "exact", "medium",
    "Devices that reached a first successful turn, by how many top-level turns failed first: none, 1 to 2, or 3 or more.",
    [DEVICE, "Devices that never reached a successful turn are not in this distribution; they appear as the drop in the funnel.", `A band with fewer than ${MIN_CELL_REPORTS} devices is suppressed.`]),
  d("feature_adoption", "Feature use", "device-days", "exact", "high",
    "Days on which a device used the feature in an interactive run, split by first use on that ledger, repeat use (previous use within 28 days) and returning use (previous use more than 28 days ago). Share of engaged days divides by engaged device-days in the period.",
    [DEVICE, "A device-day is one device on one UTC day; heavy use on one day still counts once.", "On a device that existed before the schema 7 client, a first recorded use in its first 31 days is reported as returning because its history is unknown, which raises returning use while clients upgrade. A first recorded use after that is reported as first.", `Features and individual stages with fewer than ${MIN_CELL_REPORTS} reports in the period are suppressed.`, LATE]),
  d("feature_repeat_share", "Repeat share", "share of device-days", "derived", "high",
    "Repeat device-days divided by all device-days for the feature in the period. A high share means the feature is used again within four weeks by the devices that try it.",
    [DEVICE, "A new feature has a low repeat share until its first users have had time to come back."]),
  d("turn_success_rate", "Turn success rate", "share of completed turns", "exact", "high",
    "Successful top-level turns divided by completed top-level turns (successful, failed or interrupted) in interactive runs.",
    ["Success is technical completion. It does not say whether the answer helped.", "Counter sums are sent once and never retried, so a failed upload loses that session's counts.", OPT_OUT]),
  d("turn_failure_rate", "Turn failure rate", "share of completed turns", "exact", "high",
    "Failed top-level turns divided by completed top-level turns in interactive runs.",
    ["Counter sums are sent once and never retried, so a failed upload loses that session's counts.", OPT_OUT]),
  d("turn_interruption_rate", "Interruption rate", "share of completed turns", "exact", "high",
    "Top-level turns explicitly interrupted by the person or the runtime, divided by completed top-level turns.",
    ["An interruption is not a failure and not abandonment; people interrupt to redirect work."]),
  d("auto_retry_rate", "Automatic retries per turn", "retries per submitted turn", "exact", "high",
    "Automatic request retries divided by submitted top-level turns.",
    ["A turn can retry more than once, so this can exceed 1."]),
  d("recovery_after_failure", "Recovery after a failed turn", "failed turns", "exact", "high",
    "For each failed turn, what happened next in the same session: the next turn started within 10 minutes and succeeded (recovered), it failed (repeat failure), or no turn started within 10 minutes or the session ended (unresolved). Split by failure class.",
    ["Unresolved is not abandonment. It means no retry was observed.", "The class is decided on the device from the kind of failure; no error text is collected."]),
  d("ttft", "Time to first output", "turns", "exact", "medium",
    "Top-level turns that produced output, by time from request start to first visible output, in four fixed bands. The median and 90th percentile are interpolated inside the band that contains them, assuming turns are spread evenly across the band.",
    ["Percentiles are bucket-interpolated estimates, not measured values.", "When the percentile falls in the open-ended top band only a lower bound is given."]),
  d("first_response", "Time to first successful response in a session", "sessions", "exact", "medium",
    "Sessions by time from session start to the completion of the first successful turn, in four fixed bands, plus sessions with no successful turn.",
    ["A session with no successful turn can be a session where nothing was asked."]),
  d("tool_error_rate", "Tool error rate", "share of tool calls", "exact", "high",
    "Tool calls that ended in an error divided by all tool calls in interactive runs. The recovered share is the part of those errors followed, in the same turn, by a successful call of the same tool.",
    ["A tool error can be a valid refusal or an expected non-zero result.", "Schema 7 carries no tool names; per-tool figures come from the legacy rows."]),
  d("code_mode_funnel", "Code Mode: offered, used, succeeded", "sessions", "exact", "high",
    "Sessions in which Code Mode was in the tool catalog, sessions that called it at least once, and sessions with at least one successful call.",
    ["Counts sessions, not devices."]),
  d("sessions_ended_on_failure", "Sessions ending on a failure", "share of sessions with a turn", "exact", "high",
    "Sessions whose last top-level turn failed, divided by sessions with at least one turn.",
    ["Ending on a failure is an abandonment indicator, not proof that the person gave up."]),
  d("model_performance", "Model and provider performance", "turns", "exact", "medium",
    "Per provider and public-catalog model: completed turns, success rate, automatic retries per turn, and time-to-first-output and total-time distributions with bucket-interpolated medians.",
    [COUNTER_CELLS, "Providers and models are closed lists on write. A model outside the bundled public catalog is stored as other and shown as uncatalogued models: custom, self-hosted or reached through a compatible endpoint. Such a row mixes many unknown models. A provider outside the built-in list is stored as other and shown as an unlisted provider.", "Different models are used for different work, so a lower success rate is not by itself a worse model.", "Percentiles are bucket-interpolated estimates."]),
  d("picker_usage", "Provider picker", "opens", "exact", "medium",
    "Times the provider picker was opened and times a row was explicitly selected. Selection rate divides selections by opens.",
    ["No provider name is collected, so this cannot say which provider was chosen.", `A surface with fewer than ${MIN_CELL_REPORTS} reporting batches is suppressed.`]),
  d("shell_funnel", "Desktop and web application workflow", "events", "exact", "medium",
    "What people did in the application window: windows that became ready, model setups finished, workspaces opened, messages sent and replies completed, with each step also shown per window opened.",
    [EVENT_COUNTS, "These are application events, not Engine turns, and are never added to turn counts.", COUNTER_CELLS]),
  d("engine_blocked_rate", "Engine blocked", "share of windows", "exact", "medium",
    "Times the application showed the Engine-unavailable view, divided by windows that became ready. Recovery is the share of those views after which the Engine became available without closing the window.",
    [EVENT_COUNTS]),
  d("reply_wait", "Reply wait in the application", "replies", "exact", "medium",
    "Messages sent from the application window by how long the reply took to start, in four fixed bands.",
    [EVENT_COUNTS]),
  d("feedback", "Feedback answers", "prompts shown", "exact", "low",
    "For each optional prompt: times it was shown, the mix of answers (yes, no, skip, ignored, never ask again), the response rate (yes plus no divided by shown) and, for no, the reason chosen from a fixed list.",
    [SELF_SELECTED, "No free text and no conversation content is ever attached.", `Prompts and reasons below ${MIN_CELL_REPORTS} reports are suppressed.`]),
  d("flush_failure_rate", "Client upload failure rate", "share of uploads", "exact", "medium",
    "Uploads that reached the network step and did not get a success answer, divided by all uploads that reached it: flush_failed / (flush_ok + flush_failed).",
    ["Reported by clients that later managed to upload, so devices that never reach the collector are invisible here."]),
  d("client_health", "Client reporting health", "events", "exact", "medium",
    "Ledger facts dropped after 7 days undelivered, events lost to bounds checks, and service starts not reported because the process was restart-looping.",
    ["Reported by clients that later managed to upload."]),
  d("schema7_adoption", "Share of activity measured exactly", "share", "derived", "low",
    "Exact launch device-days divided by legacy interactive id-days over the last 7 complete days, capped at 100%. Schema 7 clients keep sending their legacy rows during the transition, so the legacy ids include them and serve as the whole. Headline figures switch from legacy to exact when this share reaches 50%. If the share cannot be measured, available exact figures are marked low confidence.",
    ["Compares devices with rotating ids from sampled rows, so it is a rough guide to coverage, not a population share.", "Sampling lowers the legacy count and one device can hold several ids, so the share can read high or low; it is capped at 100%."]),
  d("legacy_interactive_ids", "Interactive ids per day (legacy)", "rotating ids", "legacy", "low",
    "Distinct rotating ids with a session start that UTC day from the terminal UI on a real terminal with an interactive, resume or fork start, or from an Engine started by the Desktop app.",
    [ROTATING, SAMPLED, RECEIPT, OPT_OUT]),
  d("legacy_interactive_ids_window", "Interactive ids over a window (legacy)", "rotating ids", "legacy", "low",
    "Distinct rotating ids with an interactive terminal or Desktop start anywhere in the window, each id counted once across the window. Asked as one query per window; it cannot be derived by adding days.",
    [ROTATING, SAMPLED, RECEIPT, "An id that rotated inside the window is counted twice."]),
  d("legacy_multi_day_ids", "Ids seen on two or more days (legacy)", "rotating ids", "legacy", "low",
    "Distinct rotating ids with interactive terminal starts on at least two different UTC days in the window.",
    [ROTATING, SAMPLED, RECEIPT]),
  d("legacy_classes", "Raw starts by kind (legacy)", "starts", "legacy", "low",
    "Estimated session starts per UTC day split by kind: interactive terminal, Desktop runtime, automation (exec), service (serve and MCP server), CI, and unstamped development builds. Kinds overlap: a CI start is also counted under its surface.",
    [SAMPLED, RECEIPT, "A start is a process start, including restarts."]),
  d("legacy_excluded_from_reach", "Starts excluded from reach (legacy)", "starts", "legacy", "low",
    "All estimated starts minus interactive terminal starts and Desktop runtime starts: automation, services, CI and short commands that say nothing about how many people use Codewhale.",
    [SAMPLED, RECEIPT]),
  d("legacy_restart_loop", "Restart-loop exits (legacy)", "exits", "legacy", "medium",
    "Estimated serve sessions that ended in an error in under one minute, per UTC day, and the number of distinct rotating ids producing them. Kept visible as a reliability signal and excluded from reach.",
    [SAMPLED, RECEIPT, "A candidate pattern, not a diagnosis: an individual exit cannot be joined to a start and the cause is unknown."]),
  d("legacy_model_outcomes", "Model outcomes (legacy)", "turns", "legacy", "low",
    "Estimated successful and failed turns per provider and public-catalog model from schema 4 to 6 model reports.",
    [SAMPLED, RECEIPT, `Models reported by fewer than ${MIN_CELL_REPORTS} rotating ids are suppressed.`, "Models outside the bundled public catalog are reported together per provider as uncatalogued models; such a row mixes many unknown custom or self-hosted models.", "Some completed turns have no usage record, so success counts are a lower bound."]),
  d("legacy_tool_errors", "Tool errors by tool (legacy)", "tool calls", "legacy", "low",
    "Estimated calls and unsuccessful calls per built-in tool category.",
    [SAMPLED, RECEIPT, "Unsuccessful includes valid refusals and expected non-zero results.", `Tools reported by fewer than ${MIN_CELL_REPORTS} rotating ids are suppressed.`]),
  d("legacy_exits", "Session exits by class per version (legacy)", "exits", "legacy", "low",
    "Estimated terminal session ends per version and exit class. Cells with fewer than 20 reporting ids are suppressed.",
    [SAMPLED, RECEIPT]),
  d("legacy_version_mix", "Version mix (legacy)", "rotating ids", "legacy", "low",
    "Distinct rotating ids and estimated starts per version for interactive terminal starts on stamped release builds, over the period shown.",
    [ROTATING, SAMPLED, "Version stamps are self-reported."]),
  d("sampling_quality", "Analytics Engine sampling", "share of rows stored", "legacy", "medium",
    "Rows stored divided by rows estimated from sample weights, per UTC day, and the share of stored rows carrying a weight above 1.",
    ["Available only through the SQL API; the Workers binding applies weights automatically and does not expose them."]),
  d("schema_mix", "Schema mix of starts", "share of starts", "legacy", "medium",
    "Estimated session starts per UTC day by the schema version the client reported.",
    [SAMPLED, RECEIPT]),
  d("anomaly", "Anomaly check", "robust z-score", "derived", "medium",
    "Compares a day with the same weekday in the previous 4 to 8 weeks. The baseline is the median of those days and the spread is the median absolute deviation, never taken smaller than the sampling noise expected at that volume. A day is flagged when the robust z-score is at least 3.5 in size, the change from the median is at least 20%, and the baseline has enough volume. Fewer than 4 baseline weeks returns insufficient history.",
    ["The most recent days are often incomplete because reports arrive late, which can look like a drop.", "A flag says the day is unusual, not why."]),
  d("release_comparison", "Release comparison", "verdict", "derived", "medium",
    "Compares the newest released version with enough volume against the previous one on five rates: turn failure, sessions ending on failure, tool error, time to first output of 10 s or more, and upload failure. Each uses a two-proportion z-test and reports regressed, improved, no clear change or insufficient data. A verdict needs at least 200 observations on each side, a z-score of at least 2.58 in size, and a difference of at least 0.5 percentage points and 10% of the earlier rate.",
    [CLUSTERED, "Early adopters of a release differ from everyone else, so some difference is expected without any change in the product.", "Pre-release builds are left out.", "A version outside the collector's list of released lines is stored as other. It stays in every total and in the version mix as other or unlisted version, and cannot be compared as a release."]),
  d("legacy_release_signal", "Release signal from session exits (legacy)", "share of session ends", "legacy", "low",
    "Share of terminal session ends on a version whose exit class was error or panic, for the newest released version with at least 200 estimated session ends against the one before, over the period shown. Versions with any suppressed exit class are excluded. The same two-proportion test and thresholds apply as in the release comparison.",
    [SAMPLED, RECEIPT, "Counts are estimates from sample weights, which makes the test approximate.", "A session exit says nothing about whether turns succeeded; it is a coarse stand-in until exact turn outcomes arrive.", "Pre-release builds are left out."]),
  d("struggle_score", "Priority score", "turn-equivalents", "derived", "low",
    "Score = affected volume × severity weight. Weights convert each kind of problem to a rough number of lost turns: a new device lost before its first success 20; a failed turn that was not recovered 1; a model's failed turns above the all-model average 1, or 0.2 when the row is uncatalogued models (every custom or self-hosted model behind one provider or compatible endpoint, which cannot be acted on as one model); a tool's unsuccessful calls above the all-tool average 0.02; an application window left blocked on the Engine 10; a no answer with a reason 10; a machine in a restart loop 20. Items are ranked by score; ties rank the higher-confidence source first.",
    ["The weights are judgment calls, written down so they can be argued with. They are not measured.", "An item states what the data shows and never a cause."]),
  d("trust_grade", "Telemetry trust", "grade", "derived", "medium",
    "A checklist, not a score. Each item is measured against two thresholds and shown as good, watch or poor, or not measured. The overall grade is the worst graded item: poor if any is poor, watch if any is on watch or a required item is not measured, otherwise good. The items causing the grade are named. Items that describe the legacy rows stop counting toward the grade once exact totals cover at least 80% of interactive activity; they stay visible.",
    ["Thresholds are fixed judgment calls listed with each item."]),
];

const BY_ID = new Map(CATALOG.map((entry) => [entry.id, entry]));

export function descriptor(id: string, override: Partial<Pick<Descriptor, "confidence" | "source">> & { caveats?: string[] } = {}): Descriptor {
  const base = BY_ID.get(id);
  if (!base) throw new Error(`unknown metric ${id}`);
  return { ...base, ...override, caveats: [...base.caveats, ...(override.caveats ?? [])] };
}

const SOURCE_TEXT: Record<Source, string> = {
  exact: "Exact daily totals (schema 7)",
  legacy: "Legacy sampled rows (schema 1–6)",
  derived: "Derived",
};

export function renderCatalogMarkdown(catalog: readonly Descriptor[] = CATALOG): string {
  const lines = [
    "# Codewhale metrics dictionary",
    "",
    "Generated from `telemetry-stats/src/metrics/catalog.ts`. Every figure on the founder dashboard carries one of these entries.",
    "",
    `Any breakdown cell built from fewer than ${MIN_CELL_REPORTS} reports is suppressed. Totals are shown.`,
    "",
    "The exact totals are marginal: no stored row holds both a version and an operating system, and gap and age are never stored with either. This limits what can be learned about one device; it does not make it impossible. Where two totals for the same day each rest on one or two reports, their values can be matched across totals, which is why small cells are suppressed and access to the table is restricted to operators.",
    "",
  ];
  for (const entry of catalog) {
    lines.push(`## ${entry.label}`, "", `- Id: \`${entry.id}\``, `- Unit: ${entry.unit}`, `- Source: ${SOURCE_TEXT[entry.source]}`, `- Confidence: ${entry.confidence}`, "", entry.definition, "");
    if (entry.caveats.length > 0) {
      lines.push("Known biases and limits:", "");
      for (const caveat of entry.caveats) lines.push(`- ${caveat}`);
      lines.push("");
    }
  }
  return `${lines.join("\n").trimEnd()}\n`;
}
