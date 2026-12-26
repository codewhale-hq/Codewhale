import type { Annotation, ExactData, ExactWindow, StoreSize } from "./exact-store";
import { exactWindow } from "./exact-store";
import { scanSeries } from "./intel/anomaly";
import type { AnomalyFinding, AnomalySeries, SeriesPoint } from "./intel/anomaly";
import { compareLegacyExits, compareReleases, compareVersions, parseVersion } from "./intel/release";
import { rankStruggles } from "./intel/struggle";
import { weeklySummary } from "./intel/summary";
import { buildTrust } from "./intel/trust";
import type { LegacyData } from "./legacy";
import { activationFunnel } from "./metrics/activation";
import { HEADLINE_TRACK, activitySeries, dailyActives, deviceDays, stickiness, tracksSeen, windowActives, windowNew } from "./metrics/activity";
import { CATALOG, descriptor } from "./metrics/catalog";
import { addDays, dayNumber, dayRange } from "./metrics/days";
import { ExactIndex, counters, groupCounters, n } from "./metrics/exact-index";
import { featureAdoption, featureCounts, featureUse } from "./metrics/features";
import { feedbackSummary } from "./metrics/feedback";
import { isUncatalogued, modelLabel, providerLabel, versionLabel } from "./metrics/labels";
import { summarizeHealth } from "./metrics/health";
import { modelPerformance } from "./metrics/models";
import { summarizeOutcomes, turnsCompleted } from "./metrics/outcomes";
import { pickerUsage } from "./metrics/picker";
import { cohortWeeks, firstWeekReturn, pooledRetention } from "./metrics/retention";
import { shellUsage, summarizeShell } from "./metrics/shell";
import { MIN_CELL_REPORTS, cell, isSuppressed, reportCount, reportsOf, visibleOrder } from "./metrics/suppress";
import type { Confidence, Descriptor, ExactRow } from "./metrics/types";

export const HEADLINE_SWITCH_SHARE = 0.5;
export const RETENTION_MIN_WINDOW_DAYS = 60;
const RUN_CLASSES = ["interactive", "automation", "service", "ci", "dev", "internal"] as const;
const OLD_SCHEMAS = ["1", "2", "3"];
const SCHEMAS = ["1", "2", "3", "4", "5", "6", "7", "other"];

export interface Metric extends Descriptor {
  value: number | null;
  previous: number | null;
  change: number | null;
  change_kind: "relative" | "points" | null;
  format: "count" | "share" | "ratio";
  note: string | null;
}

export interface OverviewInput {
  now: Date;
  days: number;
  exact: ExactData | null;
  exactError: string | null;
  legacy: LegacyData | null;
  legacyError: string | null;
  annotations: Annotation[];
  store?: StoreSize | null;
}

function relative(value: number | null, previous: number | null): number | null {
  if (value === null || previous === null || previous <= 0) return null;
  return (value - previous) / previous;
}

function points(value: number | null, previous: number | null): number | null {
  return value === null || previous === null ? null : value - previous;
}

function mean(values: number[]): number | null {
  return values.length === 0 ? null : values.reduce((sum, value) => sum + value, 0) / values.length;
}

function lastCompleteDay(now: Date): string {
  return new Date(Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate()) - 86_400_000).toISOString().slice(0, 10);
}

class LegacyDaily {
  private readonly values = new Map<string, number>();
  readonly latest: string | null;

  constructor(legacy: LegacyData | null) {
    let latest: string | null = null;
    for (const row of legacy?.daily ?? []) {
      this.values.set(`${row.metric}|${row.day}`, row.value);
      if (row.metric === "legacy_all_starts" && row.value > 0 && (latest === null || row.day > latest)) latest = row.day;
    }
    this.latest = latest;
  }

  get(metric: string, day: string): number | null {
    return this.values.get(`${metric}|${day}`) ?? null;
  }

  sum(metric: string, from: string, to: string): number {
    return dayRange(from, to).reduce((total, day) => total + (this.get(metric, day) ?? 0), 0);
  }

  mean(metric: string, from: string, to: string): number | null {
    return mean(dayRange(from, to).map((day) => this.get(metric, day)).filter((value): value is number => value !== null));
  }

  covers(metric: string, from: string, to: string): boolean {
    return dayRange(from, to).some((day) => this.get(metric, day) !== null);
  }
}

export function buildOverview(input: OverviewInput) {
  const through = lastCompleteDay(input.now);
  const window: ExactWindow = exactWindow(through, input.days);
  const { current_from: from, previous_from: previousFrom, previous_to: previousTo } = window;
  const exact = input.exact;
  const legacy = input.legacy;
  const daily = new LegacyDaily(legacy);

  const activity = new ExactIndex(exact?.activity ?? []);
  const launch = new ExactIndex(exact?.launch ?? []);
  const classes = new ExactIndex(exact?.classes ?? []);
  const activation = new ExactIndex(exact?.activation ?? []);
  const feature = new ExactIndex(exact?.feature ?? []);
  const outcomeDaily = new ExactIndex(exact?.outcomeDaily ?? []);
  const shellDaily = new ExactIndex(exact?.shellDaily ?? []);
  const healthDaily = new ExactIndex(exact?.healthDaily ?? []);
  const versions = new ExactIndex(exact?.versions ?? []);
  const inCurrent = (row: ExactRow) => row.day >= from;
  const inPrevious = (row: ExactRow) => row.day < from && row.day >= previousFrom;

  const weekFrom = addDays(through, -6);
  const exactLaunch7 = launch.sum("activity_gap", weekFrom, through);
  const legacyReach7 = legacy && !legacy.failed.includes("daily_interactive_reach") && daily.covers("legacy_interactive_reach_ids", weekFrom, through)
    ? daily.sum("legacy_interactive_reach_ids", weekFrom, through)
    : null;
  const exactEngaged7 = windowActives(activity, HEADLINE_TRACK, through, 7);
  const adoptionShare = exact && legacyReach7 !== null && legacyReach7 > 0 ? Math.min(1, exactLaunch7 / legacyReach7) : null;
  const headlineSource: "exact" | "legacy" = exactEngaged7 === 0 ? "legacy" : adoptionShare === null || adoptionShare >= HEADLINE_SWITCH_SHARE ? "exact" : "legacy";

  const exactConfidence = (base: Confidence): { confidence: Confidence; caveats: string[] } => {
    if (adoptionShare === null) return { confidence: "low", caveats: ["Interactive coverage is unknown because the source comparison is unavailable."] };
    if (adoptionShare >= 0.8) return { confidence: base, caveats: [] };
    const caveat = `Covers only devices on schema 7 clients, about ${Math.round(adoptionShare * 100)}% of interactive activity in the last 7 days.`;
    return { confidence: adoptionShare < HEADLINE_SWITCH_SHARE ? "low" : base === "high" ? "medium" : base, caveats: [caveat] };
  };
  const describe = (id: string): Descriptor => {
    const base = descriptor(id);
    return base.source === "legacy" ? base : descriptor(id, exactConfidence(base.confidence));
  };
  const metric = (id: string, format: Metric["format"], value: number | null, previous: number | null, note: string | null = null): Metric => ({
    ...describe(id),
    value,
    previous,
    change: format === "count" ? relative(value, previous) : points(value, previous),
    change_kind: value === null || previous === null ? null : format === "count" ? "relative" : "points",
    format,
    note,
  });

  const exactHasActivity = activity.has("activity_gap");
  const stick = stickiness(activity, HEADLINE_TRACK, through);
  const stickBefore = stickiness(activity, HEADLINE_TRACK, addDays(through, -28));
  const active28 = windowActives(activity, HEADLINE_TRACK, through, 28);
  const active28Before = windowActives(activity, HEADLINE_TRACK, addDays(through, -28), 28);
  const exactTiles: Metric[] = !exactHasActivity
    ? []
    : [
        metric("engaged_devices_daily", "count", deviceDays(activity, HEADLINE_TRACK, from, through) / input.days, deviceDays(activity, HEADLINE_TRACK, previousFrom, previousTo) / input.days, `Mean over the ${input.days} days shown. ${dailyActives(activity, HEADLINE_TRACK, through).toLocaleString("en-US")} on ${through}.`),
        metric("engaged_devices_7d", "count", exactEngaged7, windowActives(activity, HEADLINE_TRACK, addDays(through, -7), 7), "7 days ending on the last complete day, against the 7 days before."),
        metric("engaged_devices_28d", "count", active28, active28Before, `28 days ending on the last complete day, against the 28 days before. 30-day figure: ${windowActives(activity, HEADLINE_TRACK, through, 30).toLocaleString("en-US")}.`),
        metric("new_devices", "count", activity.sum("activity_gap", from, through, (row) => row.k1 === "home" && row.k4 === "new"), activity.sum("activity_gap", previousFrom, previousTo, (row) => row.k1 === "home" && row.k4 === "new"), `First engaged day fell in the ${input.days} days shown.`),
        metric("returning_devices", "count", active28 - windowNew(activity, HEADLINE_TRACK, through, 28), active28Before - windowNew(activity, HEADLINE_TRACK, addDays(through, -28), 28), "Engaged in the last 28 days and first engaged before them."),
        metric("stickiness", "ratio", stick.ratio, stickBefore.ratio, "Mean daily engaged devices divided by 28-day engaged devices."),
      ];

  const win = { ...legacy?.windows };
  for (const key of ["terminal_7d", "terminal_30d", "desktop_7d", "desktop_30d", "multi_day_7d", "multi_day_30d"] as const) {
    if ((win[key] ?? 0) < MIN_CELL_REPORTS) delete win[key];
  }
  const surfaceIds = (metric: string, day: string) => {
    const ids = daily.get(metric, day);
    return ids === null ? null : reportCount(ids);
  };
  const legacyStarts = legacy ? daily.sum("legacy_all_starts", from, through) : 0;
  const legacyReachStarts = legacy ? daily.sum("legacy_interactive_terminal_starts", from, through) + daily.sum("legacy_desktop_starts", from, through) : 0;
  const legacyStartsBefore = legacy ? daily.sum("legacy_all_starts", previousFrom, previousTo) : 0;
  const legacyReachStartsBefore = legacy ? daily.sum("legacy_interactive_terminal_starts", previousFrom, previousTo) + daily.sum("legacy_desktop_starts", previousFrom, previousTo) : 0;
  const previousCovered = legacy !== null && daily.covers("legacy_all_starts", previousFrom, previousTo);
  const legacyTiles: Metric[] = !legacy
    ? []
    : [
        metric("legacy_interactive_ids", "count", daily.mean("legacy_interactive_reach_ids", from, through), previousCovered ? daily.mean("legacy_interactive_reach_ids", previousFrom, previousTo) : null, `Mean over the ${input.days} days shown. Rotating ids, sampled: not people.`),
        metric("legacy_interactive_ids_window", "count", win.reach_7d ?? null, win.reach_7d_previous ?? null, "7 days ending on the last complete day, against the 7 days before."),
        { ...metric("legacy_interactive_ids_window", "count", win.reach_30d ?? null, win.reach_30d_previous ?? null, `30 days ending on the last complete day. ${win.terminal_30d !== undefined && win.desktop_30d !== undefined ? `Terminal ${win.terminal_30d.toLocaleString("en-US")}, Desktop runtime ${win.desktop_30d.toLocaleString("en-US")}. The two overlap.` : "Surface counts unavailable or below the reporting threshold."}`), label: "Interactive ids, 30 days (legacy)" },
        { ...metric("legacy_multi_day_ids", "count", win.multi_day_30d ?? null, null, `Terminal ids seen on two or more days in 30 days. ${win.multi_day_7d !== undefined ? `In 7 days: ${win.multi_day_7d.toLocaleString("en-US")}.` : "The 7-day count is unavailable or below the reporting threshold."}`), label: "Ids seen on 2+ days, 30 days (legacy)" },
        metric("legacy_excluded_from_reach", "share", legacyStarts > 0 ? (legacyStarts - legacyReachStarts) / legacyStarts : null, previousCovered && legacyStartsBefore > 0 ? (legacyStartsBefore - legacyReachStartsBefore) / legacyStartsBefore : null, `${Math.round(legacyStarts - legacyReachStarts).toLocaleString("en-US")} of ${Math.round(legacyStarts).toLocaleString("en-US")} estimated starts were automation, services, CI or short commands.`),
      ];
  if (legacyTiles.length > 0) legacyTiles[1] = { ...legacyTiles[1], label: "Interactive ids, 7 days (legacy)" };

  const seriesStart = from;
  const exactSeries = exactHasActivity ? activitySeries(activity, HEADLINE_TRACK, seriesStart, through) : [];
  const exactByDay = new Map(exactSeries.map((point) => [point.day, point]));
  const days = dayRange(seriesStart, through);
  const series = days.map((day) => {
    const point = exactByDay.get(day);
    const allStarts = daily.get("legacy_all_starts", day);
    const reachStarts = (daily.get("legacy_interactive_terminal_starts", day) ?? 0) + (daily.get("legacy_desktop_starts", day) ?? 0);
    return {
      day,
      exact: point ? { engaged: point.active, new: point.new, returning: point.returning, engaged_7d: point.active_7d, engaged_28d: point.active_28d, launched: launch.sumOn("activity_gap", day) } : null,
      legacy: allStarts === null
        ? null
        : {
            interactive_ids: daily.get("legacy_interactive_reach_ids", day),
            terminal_ids: surfaceIds("legacy_interactive_terminal_ids", day),
            desktop_ids: surfaceIds("legacy_desktop_ids", day),
            all_starts: allStarts,
            excluded_starts: Math.max(0, allStarts - reachStarts),
            restart_loop_exits: daily.get("legacy_restart_loop_exits", day) ?? 0,
          },
    };
  });

  const retentionDays = Math.max(input.days, RETENTION_MIN_WINDOW_DAYS);
  const cohortFrom = addDays(through, 1 - retentionDays);
  const curve = pooledRetention(activity, HEADLINE_TRACK, cohortFrom, through, through);
  const curveBefore = pooledRetention(activity, HEADLINE_TRACK, addDays(cohortFrom, -retentionDays), addDays(cohortFrom, -1), addDays(cohortFrom, -1));
  const firstWeek = firstWeekReturn(activity, HEADLINE_TRACK, cohortFrom, through, through);
  const retentionCell = <T extends typeof firstWeek>(point: T) => ({
    ...point,
    cohort: reportCount(point.cohort),
    returned: cell(point.cohort, point.returned),
    rate: point.cohort >= MIN_CELL_REPORTS ? point.rate : null,
    too_few: point.cohort < MIN_CELL_REPORTS,
  });
  const retention = {
    ...describe("retention_day_n"),
    available: exactHasActivity,
    cohort_window: { from: cohortFrom, to: through, days: retentionDays },
    curve: curve.map(retentionCell),
    callouts: [1, 7, 30].map((day) => ({
      ...retentionCell(curve[day]),
      previous_rate: curveBefore[day].cohort >= MIN_CELL_REPORTS ? curveBefore[day].rate : null,
    })),
    first_week_return: { ...describe("first_week_return"), ...retentionCell(firstWeek) },
    cohort_weeks: cohortWeeks(activity, HEADLINE_TRACK, addDays(through, -83), through)
      .map((week) => ({ ...week, cohort: reportCount(week.cohort) })),
  };

  const funnel = activationFunnel(activation, from, through);
  const funnelBefore = activationFunnel(activation, previousFrom, previousTo);
  const activationSection = {
    ...describe("activation_funnel"),
    available: activation.has("activation"),
    funnel,
    previous: funnelBefore.stages.map((stage) => ({ stage: stage.stage, count: stage.count, share_of_first_launch: stage.share_of_first_launch })),
    metrics: [describe("activation_elapsed"), describe("activation_failed_before")],
  };

  const surfaceNames = tracksSeen(activity, addDays(through, -27), through, "engaged", "interactive");
  const surfaceReports = new Map(surfaceNames.map((scope) => [scope, deviceDays(activity, { ...HEADLINE_TRACK, scope }, addDays(through, -27), through)]));
  const surfaceSum28 = surfaceNames.reduce((total, scope) => total + windowActives(activity, { ...HEADLINE_TRACK, scope }, through, 28), 0);
  const outcomeSurface = groupCounters((exact?.outcomeSurface ?? []).filter(inCurrent), (row) => row.k1);
  const surfaces = {
    ...describe("engaged_devices_28d"),
    available: surfaceNames.length > 0,
    home_28d: active28,
    multi_surface_excess: surfaceNames.length > 0 && [...surfaceReports.values()].every((reports) => reports >= MIN_CELL_REPORTS) && surfaceSum28 >= active28 ? surfaceSum28 - active28 : null,
    multi_surface_note: "Sum of per-surface devices minus all devices. It equals the devices engaged on two surfaces when no device uses three.",
    by_surface: surfaceNames.map((scope) => {
      const track = { ...HEADLINE_TRACK, scope };
      const reports = surfaceReports.get(scope) ?? 0;
      const weekReports = deviceDays(activity, track, weekFrom, through);
      const priorReports = deviceDays(activity, track, addDays(through, -55), addDays(through, -28));
      const periodReports = deviceDays(activity, track, from, through);
      const surfaceOutcome = outcomeSurface.get(scope) ?? {};
      return {
        surface: scope,
        reports: reportCount(reports),
        devices: cell(reports, {
          engaged_7d: cell(weekReports, windowActives(activity, track, through, 7)),
          engaged_28d: windowActives(activity, track, through, 28),
          engaged_28d_previous: cell(priorReports, windowActives(activity, track, addDays(through, -28), 28)),
          mean_daily: cell(periodReports, periodReports / input.days),
          share_of_home_28d: active28 > 0 ? windowActives(activity, track, through, 28) / active28 : null,
        }),
        turns_completed: cell(reportsOf(surfaceOutcome), turnsCompleted(surfaceOutcome)),
      };
    }),
    run_classes: RUN_CLASSES.map((runClass) => {
      const launched = classes.sum("activity_gap", from, through, (row) => row.k2 === runClass && row.k3 === "launch");
      const engaged = classes.sum("activity_gap", from, through, (row) => row.k2 === runClass && row.k3 === "engaged");
      return { run_class: runClass, launch_device_days: reportCount(launched), engaged_device_days: reportCount(engaged), mean_daily_launch: cell(launched, launched / input.days), mean_daily_engaged: cell(engaged, engaged / input.days) };
    }),
    run_classes_note: "Device-days in the period by run class, decided on the device. Only the interactive class counts toward engaged devices.",
  };

  const engagedDays = deviceDays(activity, HEADLINE_TRACK, from, through);
  const previousEngagedDays = deviceDays(activity, HEADLINE_TRACK, previousFrom, previousTo);
  const featureRows = featureAdoption(feature, from, through, engagedDays);
  const outcomeNow = counters(outcomeDaily.between("outcome", from, through));
  const outcomeBefore = counters(outcomeDaily.between("outcome", previousFrom, previousTo));
  const outcomes = summarizeOutcomes(outcomeNow);
  const outcomesBefore = summarizeOutcomes(outcomeBefore);
  const features = {
    ...describe("feature_adoption"),
    available: feature.has("feature"),
    engaged_device_days: engagedDays,
    rows: featureRows.map((row) => {
      const before = featureCounts(feature, previousFrom, previousTo, "interactive", row.feature);
      return { ...row, previous: featureUse(before, previousEngagedDays) };
    }),
    code_mode: { ...describe("code_mode_funnel"), ...outcomes.code_mode, previous: outcomesBefore.code_mode },
    metrics: [describe("feature_repeat_share")],
  };

  const outcomeDays = dayRange(window.daily_from, through).map((day) => ({ day, c: counters(outcomeDaily.on("outcome", day)) }));
  const outcomesSection = {
    ...describe("turn_success_rate"),
    available: outcomeDaily.has("outcome"),
    current: outcomes,
    previous: {
      turns_completed: outcomesBefore.turns_completed,
      turn_success: outcomesBefore.turn_success,
      turn_failure: outcomesBefore.turn_failure,
      turn_interruption: outcomesBefore.turn_interruption,
      sessions_ended_on_failure: outcomesBefore.sessions_ended_on_failure,
      tool_error: outcomesBefore.tool_error,
      ttft_p50: outcomesBefore.ttft_p50,
      ttft_slow: outcomesBefore.ttft_slow,
      auto_retries_per_turn: outcomesBefore.auto_retries_per_turn,
    },
    daily: outcomeDays
      .filter((item) => item.day >= from)
      .map(({ day, c }) => {
        const completed = turnsCompleted(c);
        return {
          day,
          turns_completed: completed,
          failure_rate: completed > 0 ? n(c, "turns_failed") / completed : null,
          ended_on_failure_rate: n(c, "sessions_with_turn") > 0 ? n(c, "sessions_ended_on_failure") / n(c, "sessions_with_turn") : null,
          tool_error_rate: n(c, "tool_calls") > 0 ? n(c, "tool_errors") / n(c, "tool_calls") : null,
        };
      }),
    by_run_class: [...groupCounters((exact?.outcomeClass ?? []).filter(inCurrent), (row) => row.k2)]
      .sort(([nameA, a], [nameB, b]) => visibleOrder(reportsOf(b)) - visibleOrder(reportsOf(a)) || nameA.localeCompare(nameB))
      .map(([runClass, c]) => ({ run_class: runClass, reports: reportCount(reportsOf(c)), sessions: cell(reportsOf(c), n(c, "sessions")), turns_completed: cell(reportsOf(c), turnsCompleted(c)) })),
    metrics: ["turn_failure_rate", "turn_interruption_rate", "auto_retry_rate", "recovery_after_failure", "ttft", "first_response", "tool_error_rate", "sessions_ended_on_failure"].map(describe),
  };

  const legacyFrom = legacy && legacy.period_from > from ? legacy.period_from : from;
  const legacyPeriod = { from: legacyFrom, to: through, days: dayNumber(through) - dayNumber(legacyFrom) + 1 };
  const legacyDailyDays = legacy ? days.filter((day) => daily.get("legacy_all_starts", day) !== null).length : 0;
  const modelRows = (exact?.model ?? []).filter(inCurrent);
  const performance = modelPerformance(modelRows);
  const models = {
    ...describe("model_performance"),
    available: modelRows.length > 0,
    all: performance.all,
    reports: performance.reports,
    providers: performance.providers.map((row) => ({ ...row, label: providerLabel(row.provider) })),
    models: performance.models.map((row) => ({ ...row, label: modelLabel(row.provider, row.model), uncatalogued: isUncatalogued(row.model) })),
    legacy: legacy?.models ? { ...describe("legacy_model_outcomes"), window: legacyPeriod, models: legacy.models.map((row) => ({ ...row, label: modelLabel(row.provider, row.model), uncatalogued: isUncatalogued(row.model) })) } : null,
  };

  const shellNow = (exact?.shellDaily ?? []).filter(inCurrent);
  const shellAll = shellUsage(shellNow);
  const shellBefore = summarizeShell(counters((exact?.shellDaily ?? []).filter(inPrevious)));
  const shell = {
    ...describe("shell_funnel"),
    available: shellAll.present,
    all: shellAll.all,
    reports: shellAll.reports,
    by_surface: shellAll.by_surface,
    previous: { window_ready: shellBefore.window_ready, engine_blocked: shellBefore.engine_blocked, funnel: shellBefore.funnel },
    metrics: [describe("engine_blocked_rate"), describe("reply_wait")],
  };

  const feedbackAll = feedbackSummary((exact?.feedback ?? []).filter(inCurrent));
  const feedback = {
    ...describe("feedback"),
    available: feedbackAll.present,
    shown: feedbackAll.shown,
    prompts: feedbackAll.prompts.map((row) =>
      row.shown < MIN_CELL_REPORTS ? { prompt: row.prompt, label: row.label, suppressed: true } : row,
    ),
  };

  const pickerNow = pickerUsage((exact?.picker ?? []).filter(inCurrent));
  const pickerBefore = pickerUsage((exact?.picker ?? []).filter(inPrevious));
  const picker = { ...describe("picker_usage"), available: pickerNow.present, all: pickerNow.all, by_surface: pickerNow.by_surface, previous: pickerBefore.all };

  const healthNow = summarizeHealth(counters(healthDaily.between("health", from, through)));
  const ingestNow = counters((exact?.ingest ?? []).filter(inCurrent));
  const health = { ...describe("client_health"), available: healthNow.present, current: healthNow, previous: summarizeHealth(counters(healthDaily.between("health", previousFrom, previousTo))), schema7_batches: n(ingestNow, "batches"), schema7_events: n(ingestNow, "events"), metrics: [describe("flush_failure_rate")] };

  const loopExits = legacy ? daily.sum("legacy_restart_loop_exits", from, through) : 0;
  const loopIds = legacy ? daily.mean("legacy_restart_loop_ids", from, through) : null;
  const sampling7 = legacy
    ? { stored: daily.sum("sampling_stored_rows", weekFrom, through), estimated: daily.sum("sampling_estimated_rows", weekFrom, through), weighted: daily.sum("sampling_weighted_rows", weekFrom, through) }
    : { stored: 0, estimated: 0, weighted: 0 };
  const samplingMeasurable = legacy !== null && daily.covers("sampling_estimated_rows", weekFrom, through);
  const schemaTotals = SCHEMAS.map((schema) => ({ schema, starts: legacy ? daily.sum(`legacy_schema_${schema}_starts`, from, through) : 0 }));
  const schemaStarts = schemaTotals.reduce((total, item) => total + item.starts, 0);
  const oldSchema7 = legacy ? OLD_SCHEMAS.reduce((total, schema) => total + daily.sum(`legacy_schema_${schema}_starts`, weekFrom, through), 0) : 0;
  const allSchema7 = legacy ? SCHEMAS.reduce((total, schema) => total + daily.sum(`legacy_schema_${schema}_starts`, weekFrom, through), 0) : 0;
  const loop7 = legacy ? daily.sum("legacy_restart_loop_exits", weekFrom, through) : 0;
  const starts7 = legacy ? daily.sum("legacy_all_starts", weekFrom, through) : 0;
  const classNames = ["interactive_terminal", "desktop", "automation", "service", "ci", "unstamped"] as const;
  const legacySection = {
    available: legacy !== null,
    source: legacy?.source ?? null,
    error: input.legacyError,
    failed: legacy?.failed ?? [],
    label: "Rotating ids, sampled — not people",
    daily_from: legacy?.daily_from ?? null,
    period: legacyPeriod,
    daily_days: legacyDailyDays,
    windows: { ...describe("legacy_interactive_ids_window"), values: win, multi_day: describe("legacy_multi_day_ids") },
    classes: {
      ...describe("legacy_classes"),
      rows: classNames.map((name) => {
        const reports = daily.sum(`legacy_${name}_ids`, from, through);
        return { class: name, starts: cell(reports, daily.sum(`legacy_${name}_starts`, from, through)), mean_daily_ids: cell(reports, daily.mean(`legacy_${name}_ids`, from, through)) };
      }),
      all_starts: legacyStarts,
    },
    excluded_from_reach: { ...describe("legacy_excluded_from_reach"), starts: Math.max(0, legacyStarts - legacyReachStarts), share: legacyStarts > 0 ? (legacyStarts - legacyReachStarts) / legacyStarts : null },
    restart_loop: { ...describe("legacy_restart_loop"), exits: loopExits, mean_daily_ids: loopIds, share_of_starts: legacyStarts > 0 ? loopExits / legacyStarts : null },
    tools: legacy?.tools ? { ...describe("legacy_tool_errors"), window: legacyPeriod, rows: legacy.tools } : null,
    versions: legacy?.versions ? { ...describe("legacy_version_mix"), window: legacyPeriod, rows: legacy.versions.map((row) => ({ ...row, label: versionLabel(row.version) })) } : null,
    exits: legacy?.exits ? { ...describe("legacy_exits"), window: legacyPeriod, rows: legacy.exits.filter((row) => !isSuppressed(row.exits)) } : null,
    sampling: {
      ...describe("sampling_quality"),
      measurable: samplingMeasurable,
      stored_share_7d: samplingMeasurable && sampling7.estimated > 0 ? sampling7.stored / sampling7.estimated : null,
      weighted_share_7d: samplingMeasurable && sampling7.stored > 0 ? sampling7.weighted / sampling7.stored : null,
      daily: days.map((day) => {
        const stored = daily.get("sampling_stored_rows", day);
        const estimated = daily.get("sampling_estimated_rows", day);
        return { day, stored, estimated, stored_share: stored !== null && estimated !== null && estimated > 0 ? stored / estimated : null };
      }).filter((item) => item.stored !== null),
    },
    schema_mix: { ...describe("schema_mix"), rows: schemaTotals.filter((item) => item.starts > 0).map((item) => ({ ...item, share: schemaStarts > 0 ? item.starts / schemaStarts : null })) },
    ingest_health: legacy?.ingest_health ?? null,
  };

  const scanDays = days;
  const rateSeries = (pick: (c: Record<string, number>) => [number, number]): SeriesPoint[] => outcomeDays.map(({ day, c }) => {
    const [events, total] = pick(c);
    return { day, value: total > 0 ? events / total : null, weight: total };
  });
  const anomalyFrom = window.daily_from;
  const anomalyDays = dayRange(anomalyFrom, through);
  const candidates: AnomalySeries[] = [];
  if (exactHasActivity) {
    candidates.push(
      { id: "engaged_devices", label: "Engaged devices per day", metric: "engaged_devices_daily", kind: "count", unit: "devices", worse: "down", points: anomalyDays.map((day) => ({ day, value: dailyActives(activity, HEADLINE_TRACK, day) })) },
      { id: "new_devices", label: "New devices per day", metric: "new_devices", kind: "count", unit: "devices", worse: "down", points: anomalyDays.map((day) => ({ day, value: activity.sumOn("activity_gap", day, (row) => row.k1 === "home" && row.k4 === "new") })) },
    );
  }
  if (outcomeDaily.has("outcome")) {
    candidates.push(
      { id: "turn_failure_rate", label: "Turn failure rate", metric: "turn_failure_rate", kind: "rate", unit: "share", worse: "up", points: rateSeries((c) => [n(c, "turns_failed"), turnsCompleted(c)]) },
      { id: "sessions_ended_on_failure", label: "Sessions ending on a failure", metric: "sessions_ended_on_failure", kind: "rate", unit: "share", worse: "up", points: rateSeries((c) => [n(c, "sessions_ended_on_failure"), n(c, "sessions_with_turn")]) },
      { id: "tool_error_rate", label: "Tool error rate", metric: "tool_error_rate", kind: "rate", unit: "share", worse: "up", points: rateSeries((c) => [n(c, "tool_errors"), n(c, "tool_calls")]) },
    );
  }
  if (healthDaily.has("health")) {
    candidates.push({ id: "flush_failure_rate", label: "Client upload failure rate", metric: "flush_failure_rate", kind: "rate", unit: "share", worse: "up", points: anomalyDays.map((day) => {
      const c = counters(healthDaily.on("health", day));
      const total = n(c, "flush_ok") + n(c, "flush_failed");
      return { day, value: total > 0 ? n(c, "flush_failed") / total : null, weight: total };
    }) });
  }
  if (shellDaily.has("shell")) {
    candidates.push({ id: "engine_blocked_rate", label: "Engine blocked in the application", metric: "engine_blocked_rate", kind: "rate", unit: "share", worse: "up", points: anomalyDays.map((day) => {
      const c = counters(shellDaily.on("shell", day));
      return { day, value: n(c, "window_ready") > 0 ? n(c, "engine_blocked_view") / n(c, "window_ready") : null, weight: n(c, "window_ready") };
    }) });
  }
  if (legacy) {
    const legacyDays = dayRange(legacy.daily_from < anomalyFrom ? anomalyFrom : legacy.daily_from, through);
    const points = (name: string): SeriesPoint[] => legacyDays.map((day) => ({ day, value: daily.get(name, day) }));
    candidates.push(
      { id: "legacy_interactive_ids", label: "Interactive ids per day (legacy)", metric: "legacy_interactive_ids", kind: "count", unit: "rotating ids", worse: "down", points: points("legacy_interactive_reach_ids") },
      { id: "legacy_all_starts", label: "All raw starts per day (legacy)", metric: "legacy_classes", kind: "count", unit: "starts", worse: "either", points: points("legacy_all_starts") },
      { id: "legacy_restart_loop", label: "Restart-loop exits per day (legacy)", metric: "legacy_restart_loop", kind: "count", unit: "exits", worse: "up", points: points("legacy_restart_loop_exits") },
    );
  }
  const latest: AnomalyFinding[] = [];
  const markers: AnomalyFinding[] = [];
  for (const candidate of candidates) {
    const findings = scanSeries(candidate, scanDays);
    const last = findings[findings.length - 1];
    if (last) latest.push(last);
    for (const finding of findings) if (finding.status === "anomaly") markers.push(finding);
  }
  const anomalies = { ...describe("anomaly"), day: through, latest, markers, flagged: latest.filter((finding) => finding.status === "anomaly") };

  const outcomeByVersion = groupCounters((exact?.outcomeVersion ?? []).filter(inCurrent), (row) => row.k3);
  const healthByVersion = groupCounters((exact?.healthVersion ?? []).filter(inCurrent), (row) => row.k3);
  const compared = compareReleases(outcomeByVersion, healthByVersion);
  const comparison = compared.status !== "compared" && !outcomeDaily.has("outcome") ? { ...compared, reason: "Release comparison needs exact turn outcomes, which arrive with schema 7 clients." } : compared;
  const legacyRelease = legacy?.exits ? compareLegacyExits(legacy.exits) : null;
  const versionDays = groupCounters(versions.between("activity_version", weekFrom, through).map((row) => ({ ...row, k4: "reports" })), (row) => row.k1);
  const versionTotal = [...versionDays.values()].reduce((total, c) => total + n(c, "reports"), 0);
  const release = {
    ...describe("release_comparison"),
    ...comparison,
    version_mix_7d: [...versionDays]
      .map(([version, c]) => ({ version, label: versionLabel(version), reports: reportCount(n(c, "reports")), share: cell(n(c, "reports"), versionTotal > 0 ? n(c, "reports") / versionTotal : null) }))
      .sort((a, b) => compareVersions(b.version, a.version)),
    version_mix_note: "Share of engaged device-days in the last 7 days by reported version.",
    legacy: legacyRelease ? { ...describe("legacy_release_signal"), window: legacyPeriod, ...legacyRelease } : null,
  };

  const struggles = rankStruggles({
    activation: activationSection.available ? funnel : null,
    recovery: outcomesSection.available ? outcomes.recovery : null,
    models: models.available ? performance : null,
    legacyModels: legacy?.models ?? null,
    legacyTools: legacy?.tools ?? null,
    shell: shellAll.present ? shellAll.all : null,
    feedbackNo: feedbackAll.no_reasons,
    restartLoop: legacy && loopIds !== null ? { mean_daily_ids: loopIds, exits: loopExits, share_of_starts: legacyStarts > 0 ? loopExits / legacyStarts : null, days: legacyDailyDays } : null,
  });

  const ingestRows = legacy?.ingest_health ?? null;
  const ingestBatches = ingestRows ? ingestRows.reduce((total, row) => total + row.batches, 0) : 0;
  const ingestBad = ingestRows ? ingestRows.filter((row) => row.outcome !== "accepted").reduce((total, row) => total + row.batches, 0) : 0;
  const shellSurfaces = new Set(shellNow.map((row) => row.k1));
  const trust = buildTrust({
    exactShare: adoptionShare,
    samplingStoredShare: legacySection.sampling.stored_share_7d,
    samplingWeightedShare: legacySection.sampling.weighted_share_7d,
    samplingMeasurable,
    oldSchemaShare: legacy && allSchema7 > 0 ? oldSchema7 / allSchema7 : null,
    restartLoopShare: legacy && starts7 > 0 ? loop7 / starts7 : null,
    flushFailureRate: healthNow.flush_failure.rate,
    flushAttempts: healthNow.flush_failure.denominator,
    ingestRejectRate: ingestBatches > 0 ? ingestBad / ingestBatches : null,
    ingestBatches,
    exactLatestDay: activity.latestDay(["activity_gap"]),
    legacyLatestDay: daily.latest,
    through,
    coverage: [
      { id: "desktop_shell", label: "Desktop application counters", short: "application", present: shellSurfaces.has("desktop") },
      { id: "web_shell", label: "Web application counters", short: "web", present: shellSurfaces.has("web-app") },
      { id: "picker", label: "Provider picker counts", short: "picker", present: pickerNow.present },
      { id: "feedback", label: "Feedback answers", short: "feedback", present: feedbackAll.present },
    ],
    legacyFailed: legacy?.failed ?? [],
    legacyAvailable: legacy !== null,
    exactAvailable: exact !== null,
    store: input.store ?? null,
  });

  const summary = weeklySummary({
    through,
    headlineSource,
    coverageUnknown: adoptionShare === null,
    activity: exactHasActivity ? activity : null,
    feature: feature.has("feature") ? feature : null,
    legacyDaily: legacy?.daily ?? null,
    release: comparison,
    legacyRelease,
    struggles,
    trust,
  });

  const derived: Annotation[] = [];
  const firstSeen = new Map<string, string>();
  for (const row of exact?.versions ?? []) {
    if (row.value < MIN_CELL_REPORTS) continue;
    const seen = firstSeen.get(row.k1);
    if (seen === undefined || row.day < seen) firstSeen.set(row.k1, row.day);
  }
  for (const [version, day] of firstSeen) {
    const parsed = parseVersion(version);
    if (!parsed || parsed.pre || day <= window.daily_from) continue;
    derived.push({ day, kind: "release", label: `v${version}`, derived: true });
  }
  for (const version of legacy?.first_seen ?? []) {
    const parsed = parseVersion(version.version);
    if (!parsed || parsed.pre || !legacy || dayNumber(version.first_seen) <= dayNumber(legacy.first_seen_from) + 1) continue;
    derived.push({ day: version.first_seen, kind: "release", label: `v${version.version}`, derived: true });
  }
  const labels = new Set(input.annotations.map((item) => `${item.kind}|${item.label}`));
  const annotations = [...input.annotations];
  for (const item of derived) {
    const id = `${item.kind}|${item.label}`;
    if (labels.has(id)) continue;
    labels.add(id);
    annotations.push(item);
  }
  annotations.sort((a, b) => a.day.localeCompare(b.day) || a.kind.localeCompare(b.kind) || a.label.localeCompare(b.label));

  return {
    generated_at: input.now.toISOString(),
    data_through: through,
    period: { days: input.days, from, to: through, previous_from: previousFrom, previous_to: previousTo },
    suppression: {
      min_cell_reports: MIN_CELL_REPORTS,
      rule: `A breakdown cell built from fewer than ${MIN_CELL_REPORTS} reports is suppressed. Totals are shown.`,
      why: "The store keeps marginal totals: no row holds both a version and an operating system, and gap and age are never stored with either. That limits what can be learned about one device; it does not make it impossible, because cells resting on one or two reports can be matched across totals. Suppressing small cells is what keeps those out of view.",
    },
    sources: {
      exact: { available: exact !== null, has_data: exactHasActivity, latest_day: activity.latestDay(["activity_gap"]), error: input.exactError, schema7_batches: n(ingestNow, "batches") },
      legacy: { available: legacy !== null, source: legacy?.source ?? null, latest_day: daily.latest, error: input.legacyError, failed: legacy?.failed ?? [] },
    },
    headline: {
      source: headlineSource,
      rule: adoptionShare === null
        ? "Coverage is unknown. The headline uses available reports only."
        : `Headline figures use exact totals once they cover at least ${Math.round(HEADLINE_SWITCH_SHARE * 100)}% of interactive activity. Until then they use legacy rows.`,
      adoption: { ...descriptor("schema7_adoption"), share: adoptionShare, threshold: HEADLINE_SWITCH_SHARE, exact_launch_device_days_7d: exact ? exactLaunch7 : null, legacy_interactive_id_days_7d: legacyReach7 },
      exact: exactTiles,
      legacy: legacyTiles,
    },
    series: { from: seriesStart, to: through, days: series, metrics: ["engaged_devices_daily", "engaged_devices_7d", "engaged_devices_28d", "launch_devices_daily", "legacy_interactive_ids", "legacy_restart_loop"].map(describe) },
    retention,
    activation: activationSection,
    surfaces,
    features,
    outcomes: outcomesSection,
    models,
    shell,
    feedback,
    picker,
    health,
    legacy: legacySection,
    anomalies,
    release,
    struggles: { ...describe("struggle_score"), items: struggles },
    weekly_summary: summary,
    trust: { ...describe("trust_grade"), ...trust },
    annotations: annotations.filter((item) => item.day >= from && item.day <= through),
    catalog: CATALOG,
  };
}

export type Overview = ReturnType<typeof buildOverview>;
