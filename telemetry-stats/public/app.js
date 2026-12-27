import { attachTip, el, lineChart, mount, tipRows } from "/charts.js";
import { count, day, fullDay, points, ratio, relative, seconds, share, suppressed } from "/format.js";

const NO_EXACT = "No schema 7 reports yet; these appear after the next client release.";
const FEW = "fewer than 20 reports";
const SOURCE_TEXT = { exact: "exact", legacy: "legacy, sampled", derived: "derived" };
const STATE_WORD = { good: "good", watch: "watch", poor: "poor", not_measured: "not measured" };
const VERDICT_WORD = { regressed: "Regressed", improved: "Improved", no_clear_change: "No clear change", insufficient_data: "Not enough data" };
const SURFACE = { tui: "Terminal", desktop: "Desktop", "web-app": "Web", "vscode-extension": "VS Code", exec: "Exec", serve: "Serve", "mcp-server": "MCP server" };
const CLASS = { interactive: "Interactive", automation: "Automation", service: "Service", ci: "CI", dev: "Development builds", internal: "Internal", interactive_terminal: "Interactive terminal", desktop: "Desktop runtime", unstamped: "Unstamped builds" };

const $ = (id) => document.getElementById(id);

function fill(id, ...children) {
  $(id).replaceChildren(...children.flat().filter(Boolean));
}

function sourceTag(source) {
  return el("span", { class: "src", "data-source": source, text: SOURCE_TEXT[source] ?? source });
}

function info(metricId, label) {
  return el("button", { class: "info", type: "button", "aria-label": `Definition: ${label}`, onclick: () => openDefinitions(metricId) }, "i");
}

function empty(text) {
  return el("p", { class: "empty", text });
}

function split(rows, hidden) {
  return [rows.filter((row) => !hidden(row)), rows.filter(hidden).length];
}

function notShown(hidden, one, many, unit = "reports") {
  if (hidden === 0) return null;
  return el("p", { class: "note", text: `${count(hidden)} ${hidden === 1 ? one : many} with fewer than 20 ${unit} ${hidden === 1 ? "is" : "are"} not shown.` });
}

function versionName(version) {
  return version === "other" || version === "unknown" ? "other or unlisted version" : version;
}

function windowText(period) {
  return `${period.days} day${period.days === 1 ? "" : "s"} to ${day(period.to)}`;
}

const UNCATALOGUED = "Uncatalogued models are every custom or self-hosted model reached through that provider or a compatible endpoint, counted together. Such a row mixes many unknown models.";

function rowbar({ name, small, part, text, sub, cls = "", tip }) {
  const row = el("div", { class: "rowbar" },
    el("span", { class: "name", title: name }, name, small ? el("small", { text: small }) : null),
    el("span", { class: "track" }, el("span", { class: `fill ${cls}`, "--w": `${Math.max(0, Math.min(1, part ?? 0)) * 100}%` })),
    el("span", { class: "num" }, text, sub ? el("small", { text: ` ${sub}` }) : null),
  );
  if (tip) {
    row.tabIndex = 0;
    attachTip(row, () => tipRows(name, tip));
  }
  return row;
}

function stackbar(segments, title) {
  const total = segments.reduce((sum, segment) => sum + segment.value, 0);
  const bar = el("div", { class: "stackbar", role: "img", "aria-label": `${title}: ${segments.map((segment) => `${segment.label} ${count(segment.value)}`).join(", ")}` },
    total > 0 ? segments.filter((segment) => segment.value > 0).map((segment) => el("span", { class: segment.cls, "--g": String(segment.value) })) : el("span", { class: "empty" }),
  );
  bar.tabIndex = 0;
  attachTip(bar, () => tipRows(title, segments.map((segment) => [segment.label, `${count(segment.value)} (${share(total > 0 ? segment.value / total : null)})`])));
  return bar;
}

function legend(items) {
  return el("div", { class: "legend" }, items.map(([cls, label]) => el("span", {}, el("i", { class: cls }), label)));
}

function table(caption, headers, rows, { firstHeader = true } = {}) {
  return el("div", { class: "tablewrap" },
    el("table", {},
      caption ? el("caption", { text: caption }) : null,
      el("thead", {}, el("tr", {}, headers.map((header) => el("th", { scope: "col", text: header })))),
      el("tbody", {}, rows.map((row) => el("tr", {}, row.map((value, index) => (index === 0 && firstHeader ? el("th", { scope: "row" }, value) : el("td", {}, value)))))),
    ),
  );
}

function asData(caption, headers, rows) {
  return el("details", { class: "asdata" }, el("summary", { text: "Show as a table" }), table(caption, headers, rows));
}

function block(title, ...children) {
  return el("div", { class: "block" }, title ? el("h3", {}, title) : null, children);
}

function delta(metric) {
  if (metric.change === null || metric.change === undefined) return el("p", { class: "delta", text: metric.previous === null ? "No earlier period to compare" : "" });
  const text = metric.change_kind === "points" ? (metric.format === "ratio" ? `${metric.change > 0 ? "+" : "−"}${ratio(Math.abs(metric.change))}` : points(metric.change)) : relative(metric.change);
  const direction = metric.change > 0 ? "up" : metric.change < 0 ? "down" : "";
  return el("p", { class: "delta" }, el("span", { class: direction, text }), ` vs ${metric.format === "ratio" ? ratio(metric.previous) : metric.format === "share" ? share(metric.previous) : count(metric.previous)} before`);
}

function tile(metric) {
  const value = metric.format === "share" ? share(metric.value) : metric.format === "ratio" ? ratio(metric.value) : count(metric.value);
  const node = el("article", { class: "tile" },
    el("div", { class: "label" }, el("span", { text: metric.label }), info(metric.id, metric.label)),
    el("p", { class: "value", text: value }),
    delta(metric),
    sourceTag(metric.source),
  );
  if (metric.note) {
    node.tabIndex = 0;
    attachTip(node, () => [el("strong", { text: metric.label }), el("div", { text: metric.note }), el("div", { class: "row" }, el("span", { text: "Confidence" }), el("b", { text: metric.confidence }))]);
  }
  return node;
}

function openDefinitions(metricId) {
  const dialog = $("definitions");
  if (!dialog.open) dialog.showModal();
  for (const node of dialog.querySelectorAll(".definition.current")) node.classList.remove("current");
  if (!metricId) return;
  const target = $(`def-${metricId}`);
  if (target) {
    target.classList.add("current");
    target.scrollIntoView({ block: "start" });
  }
}

function renderDefinitions(entries) {
  fill("definitions-body", entries.map((entry) =>
    el("section", { class: "definition", id: `def-${entry.id}` },
      el("h3", { text: entry.label }),
      el("div", { class: "meta" }, sourceTag(entry.source), el("span", { text: `Confidence: ${entry.confidence}` }), el("span", { text: `Unit: ${entry.unit}` })),
      el("p", { text: entry.definition }),
      el("ul", {}, entry.caveats.map((caveat) => el("li", { text: caveat }))),
    )));
}

function renderWeek(data) {
  const summary = data.weekly_summary;
  const topics = summary.sections.filter((section) => section.id !== "priorities");
  fill("week-body",
    el("p", { class: "weekof", text: `Week of ${day(summary.week.from)} to ${fullDay(summary.week.to)}, against the week before. Release and trust lines cover the ${data.period.days} days shown.` }),
    topics.map((section) => el("p", {}, el("span", { class: "topic", text: section.title }), section.sentences.join(" "))),
  );
  const top = data.struggles.items.slice(0, 3);
  fill("priorities",
    el("h3", {}, "Fix first ", info("struggle_score", "Priority score")),
    el("p", { class: "note", text: `Over the ${data.period.days} days shown, ranked by affected volume × a written-down weight. Each line states what the data shows, not a cause.` }),
    top.length === 0
      ? empty("Nothing reached the minimum volume to rank in this period.")
      : el("ol", { class: "priorities" }, top.map((item) =>
        el("li", {}, el("details", {},
          el("summary", {}, el("span", { class: "statement", text: item.statement }), el("span", { class: "more", text: "Evidence" })),
          el("div", { class: "evidence" },
            el("dl", {}, item.evidence.flatMap((evidence) => [el("dt", { text: evidence.label }), el("dd", { text: evidence.unit === "share" ? share(evidence.value) : `${count(evidence.value)} ${evidence.unit}` })])),
            item.note ? el("p", { class: "note", text: item.note }) : null,
            el("p", { class: "note", text: `Score: ${item.why}. Confidence ${item.confidence}.` }),
            sourceTag(item.source),
          ),
        )))),
    data.struggles.items.length > 3 ? el("details", { class: "asdata" }, el("summary", { text: `All ${data.struggles.items.length} ranked items` }),
      table(null, ["Item", "Score", "Source"], data.struggles.items.map((item) => [`${item.rank}. ${item.statement}`, count(item.score), SOURCE_TEXT[item.source]]))) : null,
  );
}

function annotationsFor(data) {
  return data.annotations.map((item) => ({ day: item.day, label: item.label, kind: item.kind === "release" ? "Release" : item.kind === "incident" ? "Incident" : "Note" }));
}

function markersFor(data, id, series) {
  return data.anomalies.markers.filter((marker) => marker.id === id).map((marker) => ({ day: marker.day, series, text: `${relative(marker.change)} against the usual ${count(marker.baseline_median)} for this weekday` }));
}

function renderUsage(data) {
  const exactLead = data.headline.source === "exact";
  const adoption = data.headline.adoption;
  const lead = exactLead ? data.headline.exact : data.headline.legacy;
  fill("usage-sub", exactLead
    ? `Exact daily totals from schema 7 clients${adoption.share === null ? ", coverage unknown" : `, about ${share(adoption.share)} of interactive activity`}. Devices are not people.`
    : "Legacy rows: rotating ids, sampled. Not people, not accounts.");
  fill("usage-tiles", lead.length > 0 ? lead.map(tile) : empty("No usage totals are available from either source."));
  const days = data.series.days.map((item) => item.day);
  const chart = $("usage-chart");
  if (exactLead) {
    const anomalies = markersFor(data, "engaged_devices", "daily");
    chart.replaceChildren(
      el("div", { class: "chart-title" }, el("h3", {}, "Engaged devices"), legend([["key", "Per day"], ["key k-ink", "7 days ending that day"], ["key k-soft", "28 days ending that day"], ["key k-note", "Release or note"], ...(anomalies.length > 0 ? [["key k-anomaly", "Unusual day"]] : [])])),
      el("div", { id: "usage-plot" }),
      asData("Engaged devices by day", ["Day", "Per day", "New", "7 days", "28 days", "Launched"], data.series.days.filter((item) => item.exact).map((item) => [fullDay(item.day), count(item.exact.engaged), count(item.exact.new), count(item.exact.engaged_7d), count(item.exact.engaged_28d), count(item.exact.launched)])),
    );
    mount($("usage-plot"), 300, lineChart({
      days,
      label: "Engaged devices per day with rolling 7-day and 28-day totals",
      describe: `From ${fullDay(days[0])} to ${fullDay(days[days.length - 1])}.`,
      annotations: annotationsFor(data),
      anomalies,
      series: [
        { id: "month", label: "28 days", style: "soft", values: data.series.days.map((item) => item.exact?.engaged_28d ?? null) },
        { id: "week", label: "7 days", style: "ink", values: data.series.days.map((item) => item.exact?.engaged_7d ?? null) },
        { id: "daily", label: "per day", style: "main", wash: true, values: data.series.days.map((item) => item.exact?.engaged ?? null) },
      ],
    }));
  } else if (data.legacy.available) {
    const anomalies = markersFor(data, "legacy_interactive_ids", "ids");
    chart.replaceChildren(
      el("div", { class: "chart-title" }, el("h3", {}, "Interactive rotating ids per day"), legend([["key k-legacy", "Terminal or Desktop start, sampled rows"], ["key k-note", "Release or note"], ...(anomalies.length > 0 ? [["key k-anomaly", "Unusual day"]] : [])])),
      el("div", { id: "usage-plot" }),
      asData("Interactive rotating ids by day (legacy)", ["Day", "Interactive ids", "Terminal ids", "Desktop runtime ids", "All starts", "Excluded starts"], data.series.days.filter((item) => item.legacy).map((item) => [fullDay(item.day), count(item.legacy.interactive_ids), count(item.legacy.terminal_ids), count(item.legacy.desktop_ids), count(item.legacy.all_starts), count(item.legacy.excluded_starts)])),
    );
    mount($("usage-plot"), 300, lineChart({
      days,
      label: "Interactive rotating ids per day from legacy rows",
      describe: "Distinct rotating ids, not people.",
      annotations: annotationsFor(data),
      anomalies,
      series: [{ id: "ids", label: "ids per day", style: "legacy", values: data.series.days.map((item) => item.legacy?.interactive_ids ?? null) }],
    }));
  } else chart.replaceChildren(empty("No usage series is available: neither the exact totals nor the legacy rows answered."));

  const bridge = [];
  if (exactLead && data.legacy.available) {
    const windows = data.legacy.windows.values;
    bridge.push(block("Legacy bridge",
      el("p", { class: "note", text: "Rotating ids, sampled — not people. Shown beside the exact figures while older clients still report this way." }),
      el("div", { class: "grid3" },
        table(null, ["Rotating ids", "Count"], [
          ["Interactive, 7 days", count(windows.reach_7d)],
          ["Interactive, 30 days", count(windows.reach_30d)],
          ["Terminal, seen on 2+ days in 30", count(windows.multi_day_30d)],
          ["Interactive per day, mean", count(data.headline.legacy[0]?.value ?? null)],
        ]),
        el("div", {}, el("h4", { text: "Share of activity measured exactly" }), el("p", { class: "callout" }, el("span", { class: "value", text: share(adoption.share) })), el("p", { class: "note", text: data.headline.rule })),
        el("div", {}, el("h4", { text: "Raw starts left out of reach" }), el("p", { class: "callout" }, el("span", { class: "value", text: share(data.legacy.excluded_from_reach.share) })), el("p", { class: "note", text: `${count(data.legacy.excluded_from_reach.starts)} estimated starts from automation, services, CI and short commands.` })),
      )));
  } else if (!exactLead) {
    bridge.push(block("Exact totals",
      data.sources.exact.has_data
        ? el("div", { class: "tiles" }, data.headline.exact.map(tile))
        : empty(data.sources.exact.available ? NO_EXACT : "The exact totals store is not available. " + NO_EXACT),
      adoption.share !== null && data.sources.exact.has_data ? el("p", { class: "note", text: `Exact totals cover about ${share(adoption.share)} of interactive activity. ${data.headline.rule}` }) : null));
  }
  if (data.legacy.available) {
    const classes = data.legacy.classes;
    const visible = classes.rows.filter((row) => !suppressed(row.starts));
    const max = Math.max(1, ...visible.map((row) => row.starts));
    bridge.push(block("Where raw starts come from (legacy)",
      el("p", { class: "note", text: `Estimated process starts over ${data.legacy.daily_days} days to ${day(data.period.to)}. Kinds overlap. Only interactive terminal and Desktop runtime starts count toward reach. Classes with fewer than 20 reporting id-days are omitted.` }),
      el("div", { class: "rows" }, visible.map((row) => rowbar({ name: CLASS[row.class] ?? row.class, small: row.mean_daily_ids === null ? null : `${count(row.mean_daily_ids)} ids a day`, part: row.starts / max, cls: "legacy", text: count(row.starts), sub: "starts" })),
        rowbar({ name: "Restart-loop exits", small: data.legacy.restart_loop.mean_daily_ids === null ? null : `${count(data.legacy.restart_loop.mean_daily_ids)} ids a day`, part: data.legacy.restart_loop.exits / max, cls: "legacy", text: count(data.legacy.restart_loop.exits), sub: "exits" }))));
  }
  fill("usage-bridge", bridge);
}

function renderRetention(data) {
  const retention = data.retention;
  if (!retention.available) {
    fill("retention-sub", "Needs exact totals");
    fill("retention-body", empty(`${NO_EXACT} Rotating ids cannot be followed from one day to the next, so the legacy rows have no retention figure.`));
    return;
  }
  fill("retention-sub", `Devices that started between ${day(retention.cohort_window.from)} and ${day(retention.cohort_window.to)}, engaged again exactly N days later`);
  const curve = retention.curve.filter((point) => point.cohort_days > 0 && point.rate !== null);
  const callouts = el("div", { class: "callouts" }, retention.callouts.map((item) =>
    el("div", { class: "callout" },
      el("p", { class: "label", text: `Day ${item.n}` }),
      el("p", { class: "value", text: item.too_few ? "–" : share(item.rate) }),
      el("p", { class: "delta", text: item.too_few ? (item.cohort_days === 0 ? "No cohort is old enough yet" : "Fewer than 20 devices") : `${count(item.returned)} of ${count(item.cohort)} devices${item.previous_rate === null ? "" : `; ${share(item.previous_rate)} in the ${retention.cohort_window.days} days before`}` }),
    )));
  const first = retention.first_week_return;
  const weeks = retention.cohort_weeks.filter((week) => !suppressed(week.cohort));
  const heat = el("div", { class: "tablewrap" }, el("table", {},
    el("caption", { text: "Cohorts by starting week. Each cell is the share engaged again exactly that many days after starting." }),
    el("thead", {}, el("tr", {}, el("th", { scope: "col", text: "Week of" }), el("th", { scope: "col", text: "Devices" }), ...[1, 3, 7, 14, 21, 28, 30].map((n) => el("th", { scope: "col", text: `Day ${n}` })))),
    el("tbody", {}, weeks.map((week) => el("tr", {},
      el("th", { scope: "row", text: day(week.week) }),
      el("td", { text: count(week.cohort) }),
      ...week.cells.map((item) => el("td", { class: "heat" },
        item.rate === null ? el("span", { class: "pending", text: "not yet" })
          : suppressed(item.rate) ? el("span", { class: "pending", text: "< 20" })
            : el("span", { "--heat": `${Math.round(Math.min(1, item.rate / 0.6) * 55)}%`, text: share(item.rate, 0) }))),
    ))),
  ));
  fill("retention-body",
    el("div", { class: "grid2" },
      el("div", {},
        callouts,
        el("div", { id: "retention-plot" }),
        asData("Pooled retention by day", ["Day", "Share", "Returned", "Cohort", "Cohort days"], curve.map((point) => [`Day ${point.n}`, share(point.rate), count(point.returned), count(point.cohort), count(point.cohort_days)])),
        el("p", { class: "note" }, first.too_few ? "First-week return needs at least 20 eligible devices. " : `Returned within the first week: ${share(first.rate)} (${count(first.returned)} of ${count(first.cohort)}). `, info("first_week_return", "Returned within the first week")),
      ),
      el("div", {}, heat,
        el("p", { class: "note" }, "Retention counts a device on the exact day, not on or after it. On a pre-existing home, a track can enter a cohort if its first activity occurs more than 31 days after ledger creation. ", info("retention_day_n", "Day-N retention"))),
    ),
  );
  if (!curve.some((point) => point.n > 0)) {
    fill("retention-plot", empty("The retention curve needs at least 20 eligible devices."));
    return;
  }
  mount($("retention-plot"), 220, lineChart({
    days: curve.map((point) => point.n),
    xFormat: (n) => `Day ${n}`,
    label: "Share of a cohort engaged again N days after starting",
    describe: "Pooled over cohort days whose day N has elapsed.",
    format: (value) => share(value),
    yMax: Math.max(0.1, ...curve.filter((point) => point.n > 0).map((point) => point.rate)),
    series: [{ id: "curve", label: "of cohort", style: "main", wash: true, values: curve.map((point) => (point.n === 0 ? null : point.rate)) }],
  }));
}

function bands(buckets) {
  const [visible, hidden] = split(buckets, (bucket) => suppressed(bucket.count));
  return [
    el("div", { class: "rows" }, visible.map((bucket) => rowbar({ name: bucket.label, part: bucket.share ?? 0, cls: "soft", text: share(bucket.share), sub: count(bucket.count) }))),
    notShown(hidden, "band", "bands", "devices"),
  ];
}

function renderActivation(data) {
  const section = data.activation;
  if (!section.available) {
    fill("activation-sub", "Needs exact totals");
    fill("activation-body", empty(NO_EXACT));
    return;
  }
  const funnel = section.funnel;
  const stages = funnel.stages.filter((stage) => stage.stage !== "model_ready");
  const top = Math.max(1, stages[0].count);
  fill("activation-sub", "Devices on a fresh install reaching each step in the period");
  const success = funnel.stages[3];
  const drop = funnel.largest_drop;
  fill("activation-body", el("div", { class: "grid2" },
    block(el("span", {}, "First launch to first success ", info("activation_funnel", "Activation funnel")),
      el("div", { class: "rows" }, stages.map((stage) => rowbar({
        name: stage.label,
        small: stage.step_rate === null ? null : `${share(stage.step_rate)} of the step before`,
        part: stage.count / top,
        text: count(stage.count),
        sub: stage.share_of_first_launch === null ? "" : share(stage.share_of_first_launch),
        tip: [["Devices", count(stage.count)], ["Of first launches", share(stage.share_of_first_launch)], ["Fewer reports than the previous step", stage.lost_from_previous === null ? "–" : count(stage.lost_from_previous)]],
      }))),
      drop ? el("p", { class: "note", text: `Largest difference: ${count(drop.lost)} reports between “${stages.find((stage) => stage.stage === drop.from).label}” and “${stages.find((stage) => stage.stage === drop.to).label}”.` }) : null,
      funnel.model_ready_observed ? el("p", { class: "note", text: `Model ready was reported ${count(funnel.stages[1].count)} times. Only some clients record this step, so it is excluded from the comparison.` }) : null,
      el("p", { class: "note", text: "Steps are counted on the day they happen, so a device can launch in one period and succeed in the next." }),
    ),
    el("div", { class: "stack" },
      block(el("span", {}, "Time from first launch to first success ", info("activation_elapsed", "Time to reach a stage")),
        bands(success.elapsed.buckets),
      ),
      block(el("span", {}, "Failed turns before the first success ", info("activation_failed_before", "Failed turns before the first success")),
        bands(funnel.failed_before.buckets),
      ),
    ),
  ));
}

function renderSurfaces(data) {
  const surfaces = data.surfaces;
  const shell = data.shell;
  if (!surfaces.available && !shell.available) {
    fill("surfaces-sub", "Needs exact totals");
    fill("surfaces-body", empty(`${NO_EXACT} Until then the legacy rows count Desktop only as Engine starts: ${count(data.legacy.windows.values.desktop_30d)} rotating ids in 30 days.`));
    return;
  }
  fill("surfaces-sub", surfaces.available ? "Engaged devices in the last 28 days, by where Codewhale ran" : "Application activity with no reported engaged devices");
  const [rows, hiddenSurfaces] = split(surfaces.by_surface, (row) => suppressed(row.devices));
  const overlap = surfaces.multi_surface_excess;
  const observedCount = (value) => suppressed(value) ? FEW : count(value);
  const steps = shell.all.funnel;
  fill("surfaces-body", el("div", { class: "grid2" },
    !surfaces.available ? empty("No engaged devices reported a surface in the last 28 days.") : el("div", { class: "stack" },
      block("Terminal, Desktop and web",
        el("div", { class: "rows" }, rows.map((row) => rowbar({ name: SURFACE[row.surface] ?? row.surface, small: `${observedCount(row.devices.engaged_7d)} in 7 days`, part: row.devices.share_of_home_28d ?? 0, text: count(row.devices.engaged_28d), sub: share(row.devices.share_of_home_28d),
            tip: [["28 days", count(row.devices.engaged_28d)], ["28 days before", observedCount(row.devices.engaged_28d_previous)], ["7 days", observedCount(row.devices.engaged_7d)], ["Per day, mean", observedCount(row.devices.mean_daily)], ["Completed turns", suppressed(row.turns_completed) ? FEW : count(row.turns_completed)]] }))),
        notShown(hiddenSurfaces, "surface", "surfaces"),
        el("p", { class: "note", text: `${count(surfaces.home_28d)} devices in all. ${overlap === null ? "" : `Surface counts include ${count(overlap)} additional entries. Each extra surface on a device contributes one.`}` }),
      ),
      block("Who is running it",
        el("p", { class: "note", text: surfaces.run_classes_note }),
        table(null, ["Run class", "Launch device-days", "Engaged device-days"], surfaces.run_classes.filter((row) => !suppressed(row.launch_device_days) || !suppressed(row.engaged_device_days)).map((row) => [CLASS[row.run_class] ?? row.run_class, observedCount(row.launch_device_days), observedCount(row.engaged_device_days)])),
      ),
    ),
    block(el("span", {}, "Desktop and web application ", info("shell_funnel", "Application workflow")),
      !shell.available ? empty("No application counters yet. The Desktop and web apps report these after their next release; until then Desktop is visible only as Engine activity.") : [
        el("p", { class: "note", text: "Counts of what happened in the application window, per window opened. These are events, not devices, and are never added to Engine turns." }),
        table(null, ["Step", "Count", "Per window"], steps.map((step) => [step.label, count(step.count), ratio(step.per_window)])),
        el("div", { class: "rows block" },
          rowbar({ name: "Engine unavailable shown", small: `${share(shell.all.engine_blocked_recovered.rate)} recovered`, part: shell.all.engine_blocked.rate ?? 0, cls: "soft", text: share(shell.all.engine_blocked.rate), sub: count(shell.all.engine_blocked.numerator) }),
          rowbar({ name: "Replies that failed", part: shell.all.reply_failed.rate ?? 0, cls: "soft", text: share(shell.all.reply_failed.rate), sub: count(shell.all.reply_failed.numerator) }),
          rowbar({ name: "Retry led to a reply", part: shell.all.retry_recovered.rate ?? 0, cls: "soft", text: share(shell.all.retry_recovered.rate), sub: `of ${count(shell.all.retry_recovered.denominator)}` }),
        ),
        el("div", { class: "block" }, el("h4", {}, "Reply wait ", info("reply_wait", "Reply wait")),
          stackbar(shell.all.reply_wait.buckets.map((bucket, index) => ({ label: bucket.label, value: bucket.count, cls: ["", "c2", "c3", "neutral"][index] })), "Reply wait"),
          legend(shell.all.reply_wait.buckets.map((bucket, index) => [`swatch ${["", "c2", "c3", "neutral"][index]}`, `${bucket.label} ${share(bucket.share)}`]))),
        el("div", { class: "block" }, el("h4", { text: "Views opened, per window" }),
          el("div", { class: "rows" }, [...shell.all.views].sort((a, b) => b.opens - a.opens).slice(0, 6).map((view) => rowbar({ name: view.label, part: Math.min(1, (view.per_window ?? 0) * 4), cls: "soft", text: count(view.opens), sub: share(view.per_window) })))),
        el("p", { class: "note", text: shell.by_surface.map((row) => `${SURFACE[row.surface] ?? row.surface}: ${suppressed(row.summary) ? FEW : `${count(row.summary.window_ready)} windows`}`).join(". ") + "." }),
      ]),
  ));
}

function renderFeatures(data) {
  const features = data.features;
  if (!features.available) {
    fill("features-sub", "Needs exact totals");
    fill("features-body", empty(`${NO_EXACT} The legacy rows count tool calls, not who came back to a feature.`));
    return;
  }
  fill("features-sub", "Device-days of use in interactive runs, and how much of it is repeat use");
  const [visible, hiddenFeatures] = split(features.rows, (row) => suppressed(row.use));
  const repeatOrder = (row) => suppressed(row.use.repeat) ? -1 : row.use.repeat;
  const rows = [...visible].sort((a, b) => repeatOrder(b) - repeatOrder(a));
  const maxShare = Math.max(0.01, ...rows.map((row) => row.use.share_of_engaged_days ?? 0));
  const code = features.code_mode;
  fill("features-body",
    el("div", { class: "tablewrap" }, el("table", {},
      el("thead", {}, el("tr", {}, ["Feature", "Share of engaged days", "First, repeat, returning", "Repeat share", "Repeat days", "Before"].map((header) => el("th", { scope: "col", text: header })))),
      el("tbody", {}, rows.map((row) => el("tr", {},
          el("th", { scope: "row", text: row.label }),
          el("td", {}, el("div", { class: "rowbar" }, el("span", { class: "sr", text: "share" }), el("span", { class: "track" }, el("span", { class: "fill", "--w": `${((row.use.share_of_engaged_days ?? 0) / maxShare) * 100}%` })), el("span", { class: "num", text: share(row.use.share_of_engaged_days) }))),
          el("td", {}, [row.use.first, row.use.repeat, row.use.returning].some(suppressed) ? [row.use.first, row.use.repeat, row.use.returning].map((value) => suppressed(value) ? "–" : count(value)).join(" / ") : stackbar([{ label: "First use", value: row.use.first, cls: "c3" }, { label: "Repeat within 28 days", value: row.use.repeat, cls: "" }, { label: "Returning after 28 days", value: row.use.returning, cls: "c2" }], row.label)),
          el("td", { text: share(row.use.repeat_share) }),
          el("td", { text: suppressed(row.use.repeat) ? "–" : count(row.use.repeat) }),
          el("td", {}, suppressed(row.previous) || suppressed(row.previous.repeat) ? el("span", { class: "suppressed", text: "–" }) : count(row.previous.repeat)),
        ))),
    )),
    legend([["swatch c3", "First use on the device"], ["swatch", "Repeat within 28 days"], ["swatch c2", "Returning after 28 days"]]),
    notShown(hiddenFeatures, "feature", "features"),
    el("p", { class: "note" }, "A device-day is one device on one UTC day. Where any stage has fewer than 20 reports, the table lists first, repeat and returning counts with a dash for each hidden stage. ", info("feature_adoption", "Feature use")),
    block(el("span", {}, "Code Mode: offered, used, succeeded ", info("code_mode_funnel", "Code Mode")),
      el("div", { class: "rows" },
        rowbar({ name: "Sessions where it was offered", part: 1, cls: "soft", text: count(code.offered) }),
        rowbar({ name: "Sessions that used it", part: code.used_rate ?? 0, cls: "soft", text: count(code.used), sub: share(code.used_rate) }),
        rowbar({ name: "Sessions with a successful call", small: `${share(code.succeeded_rate)} of sessions that used it`, part: code.offered > 0 ? code.succeeded / code.offered : 0, cls: "soft", text: count(code.succeeded) }),
      )),
  );
}

function rateLine(label, current, previous, metricId) {
  const change = current.rate !== null && previous?.rate !== null && previous?.rate !== undefined ? points(current.rate - previous.rate) : "";
  return [el("span", {}, label, " ", metricId ? info(metricId, label) : null), share(current.rate), `${count(current.numerator)} of ${count(current.denominator)}`, change];
}

function renderReliability(data) {
  const section = data.outcomes;
  const legacy = data.legacy;
  const parts = [];
  if (!section.available) {
    fill("reliability-sub", "Legacy rows only");
    parts.push(empty(`${NO_EXACT} Turn outcomes, recovery after a failure and time to first output are counted on the device by schema 7 clients.`));
  } else {
    const now = section.current;
    const before = section.previous;
    fill("reliability-sub", `${count(now.turns_completed)} completed turns in interactive runs`);
    const days = section.daily.map((item) => item.day);
    const failureMarks = markersFor(data, "turn_failure_rate", "failure");
    parts.push(el("div", { class: "grid2" },
      block("Turn outcomes",
        stackbar([{ label: "Succeeded", value: now.turn_success.numerator, cls: "good" }, { label: "Interrupted", value: now.turn_interruption.numerator, cls: "neutral" }, { label: "Failed", value: now.turn_failure.numerator, cls: "bad" }], "Turn outcomes"),
        legend([["swatch good", `Succeeded ${share(now.turn_success.rate)}`], ["swatch neutral", `Interrupted ${share(now.turn_interruption.rate)}`], ["swatch bad", `Failed ${share(now.turn_failure.rate)}`]]),
        table(null, ["Measure", "Rate", "Count", "Change"], [
          rateLine("Turn failure rate", now.turn_failure, before.turn_failure, "turn_failure_rate"),
          rateLine("Interruption rate", now.turn_interruption, before.turn_interruption, "turn_interruption_rate"),
          rateLine("Sessions ending on a failure", now.sessions_ended_on_failure, before.sessions_ended_on_failure, "sessions_ended_on_failure"),
          rateLine("Tool error rate", now.tool_error, before.tool_error, "tool_error_rate"),
          [el("span", {}, "Tool errors recovered in the same turn"), share(now.tool_error_recovered.rate), `${count(now.tool_error_recovered.numerator)} of ${count(now.tool_error_recovered.denominator)}`, ""],
          [el("span", {}, "Automatic retries per turn ", info("auto_retry_rate", "Automatic retries per turn")), ratio(now.auto_retries_per_turn.rate), `${count(now.auto_retries_per_turn.numerator)} retries`, ""],
        ]),
      ),
      block("Turn failure rate by day",
        el("div", { id: "failure-plot" }),
        legend([["key", "Failed share of completed turns"], ["key k-note", "Release or note"], ...(failureMarks.length > 0 ? [["key k-anomaly", "Unusual day"]] : [])]),
        asData("Turn failure rate by day", ["Day", "Failure rate", "Completed turns", "Sessions ending on a failure", "Tool error rate"], section.daily.map((item) => [fullDay(item.day), share(item.failure_rate), count(item.turns_completed), share(item.ended_on_failure_rate), share(item.tool_error_rate)])),
      ),
    ));
    parts.push(el("div", { class: "grid2" },
      block(el("span", {}, "After a failed turn ", info("recovery_after_failure", "Recovery after a failed turn")),
        el("p", { class: "note", text: "What happened next in the same session, within 10 minutes. “No retry seen” is not abandonment." }),
        el("div", { class: "rows" }, now.recovery.map((row) => el("div", { class: "rowbar" },
          el("span", { class: "name", title: row.label }, row.label, el("small", { text: `${count(row.total)} failed turns` })),
          stackbar([{ label: "Recovered", value: row.recovered, cls: "good" }, { label: "Failed again", value: row.repeat_failure, cls: "bad" }, { label: "No retry seen", value: row.unresolved, cls: "neutral" }], row.label),
          el("span", { class: "num" }, share(row.recovered_share), el("small", { text: " recovered" })),
        ))),
        legend([["swatch good", "Recovered"], ["swatch bad", "Failed again"], ["swatch neutral", "No retry seen"]]),
      ),
      block(el("span", {}, "Time to first output ", info("ttft", "Time to first output")),
        el("div", { class: "callouts" },
          el("div", { class: "callout" }, el("p", { class: "label", text: "Median, estimated" }), el("p", { class: "value", text: seconds(now.ttft_p50) }), el("p", { class: "delta", text: before.ttft_p50.value === null ? "" : `${seconds(before.ttft_p50)} before` })),
          el("div", { class: "callout" }, el("p", { class: "label", text: "90th percentile, estimated" }), el("p", { class: "value", text: seconds(now.ttft_p90) })),
          el("div", { class: "callout" }, el("p", { class: "label", text: "10 s or more" }), el("p", { class: "value", text: share(now.ttft_slow.rate) }), el("p", { class: "delta", text: before.ttft_slow.rate === null ? "" : `${share(before.ttft_slow.rate)} before` })),
        ),
        el("div", { class: "rows" }, now.ttft.buckets.map((bucket) => rowbar({ name: bucket.label, part: bucket.share ?? 0, cls: "soft", text: share(bucket.share), sub: count(bucket.count) }))),
        el("p", { class: "note", text: "Percentiles are interpolated inside fixed bands, not measured." }),
        el("div", { class: "block" }, el("h4", {}, "First successful response in a session ", info("first_response", "First response")),
          el("div", { class: "rows" }, now.first_response.buckets.map((bucket) => rowbar({ name: bucket.label, part: bucket.share ?? 0, cls: "soft", text: share(bucket.share), sub: count(bucket.count) })))),
      ),
    ));
  }
  if (legacy.available) {
    const [tools, hiddenTools] = split(legacy.tools?.rows ?? [], (row) => suppressed(row.stats));
    const exits = (legacy.exits?.rows ?? []).filter((row) => !suppressed(row.exits));
    const span = legacy.tools ? windowText(legacy.tools.window) : "";
    parts.push(el("div", { class: "grid2" },
      block(el("span", {}, "Tool errors by tool (legacy) ", info("legacy_tool_errors", "Tool errors by tool")),
        tools.length === 0 ? empty("No tool was reported by 20 or more rotating ids in the period.") : table(`${span}, sorted by calls. Sampled estimates; unsuccessful includes valid refusals.`, ["Tool", "Calls (estimate)", "Unsuccessful", "Share"], tools.slice(0, 12).map((row) => [row.tool, count(row.stats.calls), count(row.stats.errors), share(row.stats.error_rate)])),
        tools.length > 12 ? el("p", { class: "note", text: `${count(tools.length - 12)} less-used tools are not listed.` }) : null,
        notShown(hiddenTools, "tool", "tools", "reporting ids"),
      ),
      block(el("span", {}, "Restart-loop exits (legacy) ", info("legacy_restart_loop", "Restart-loop exits")),
        el("div", { id: "loop-plot" }),
        el("p", { class: "note", text: `In ${legacy.daily_days} days: ${count(legacy.restart_loop.exits)} serve exits within a minute of starting, from about ${count(legacy.restart_loop.mean_daily_ids)} rotating ids a day: ${share(legacy.restart_loop.share_of_starts)} of all raw starts. Left out of reach, kept here as a reliability signal.` }),
        exits.length > 0 ? asData(`Terminal session exits by version, ${windowText(legacy.exits.window)} (estimates from at least 20 reporting ids per row)`, ["Version", "Exit", "Sessions"], exits.slice(0, 40).map((row) => [versionName(row.version), row.exit_class, count(row.exits)])) : null,
      ),
    ));
  }
  const health = data.health;
  if (health.available) {
    parts.push(block(el("span", {}, "Client reporting health ", info("client_health", "Client reporting health")),
      table(null, ["Measure", "Value"], [
        [el("span", {}, "Uploads that failed ", info("flush_failure_rate", "Client upload failure rate")), `${share(health.current.flush_failure.rate)} (${count(health.current.flush_failed)} of ${count(health.current.flush_failure.denominator)})`],
        ["Day reports dropped after 7 days undelivered", count(health.current.reports_expired)],
        ["Events lost to bounds checks", count(health.current.events_dropped)],
        ["Service starts not reported while restart-looping", count(health.current.restart_loop_suppressed)],
      ])));
  }
  fill("reliability-body", parts);
  if (section.available) {
    mount($("failure-plot"), 200, lineChart({
      days: section.daily.map((item) => item.day),
      label: "Turn failure rate by day",
      describe: "Failed share of completed top-level turns in interactive runs.",
      format: (value) => share(value),
      annotations: annotationsFor(data),
      anomalies: markersFor(data, "turn_failure_rate", "failure"),
      series: [{ id: "failure", label: "failed", style: "main", wash: true, values: section.daily.map((item) => item.failure_rate) }],
    }));
  }
  if (legacy.available && $("loop-plot")) {
    mount($("loop-plot"), 160, lineChart({
      days: data.series.days.map((item) => item.day),
      label: "Restart-loop exits per day from legacy rows",
      describe: "Serve sessions that ended in an error in under a minute.",
      anomalies: markersFor(data, "legacy_restart_loop", "loop"),
      series: [{ id: "loop", label: "exits per day", style: "legacy", values: data.series.days.map((item) => item.legacy?.restart_loop_exits ?? null) }],
    }));
  }
}

function renderModels(data) {
  const models = data.models;
  const parts = [];
  if (models.available) {
    const [rows, hidden] = split(models.models, (row) => suppressed(row.stats));
    const [providers, hiddenProviders] = split(models.providers, (row) => suppressed(row.stats));
    fill("models-sub", `${count(models.all.turns)} completed turns in the ${data.period.days} days shown`);
    parts.push(table(`${data.period.days} days to ${day(data.period.to)}, sorted by volume. Success is technical completion; different models are used for different work.`,
      ["Provider and model", "Turns", "Succeeded", "Failed", "Retries per turn", "First output, median", "90th", "Total time, median"],
      rows.map((row) => [row.label, count(row.stats.turns), share(row.stats.success.rate), share(row.stats.failure.rate), ratio(row.stats.retries_per_turn.rate), seconds(row.stats.ttft_p50), seconds(row.stats.ttft_p90), seconds(row.stats.wall_p50)])));
    parts.push(notShown(hidden, "provider and model pair", "provider and model pairs"));
    if (rows.some((row) => row.uncatalogued)) parts.push(el("p", { class: "note", text: UNCATALOGUED }));
    parts.push(el("p", { class: "note" }, "Medians and 90th percentiles are interpolated inside fixed bands. ", info("model_performance", "Model and provider performance")));
    parts.push(el("details", { class: "asdata" }, el("summary", { text: "By provider" }),
      table(null, ["Provider", "Turns", "Succeeded", "First output, median"], providers.map((row) => [row.label, count(row.stats.turns), share(row.stats.success.rate), seconds(row.stats.ttft_p50)])),
      notShown(hiddenProviders, "provider", "providers")));
  } else {
    fill("models-sub", models.legacy ? "Legacy rows only: outcomes, no latency" : "No model reports");
    parts.push(empty(`${NO_EXACT} Latency per model arrives with them.`));
  }
  if (models.legacy && !models.models.some((row) => !suppressed(row.stats))) {
    const [rows, hidden] = split(models.legacy.models, (row) => suppressed(row.stats));
    parts.push(block(el("span", {}, "Model outcomes (legacy) ", info("legacy_model_outcomes", "Model outcomes")),
      rows.length === 0 ? empty("No model was reported by 20 or more rotating ids in the period.") : table(`${windowText(models.legacy.window)}, sorted by volume. Sampled estimates from schema 4 to 6 clients.`, ["Provider and model", "Reported turns", "Failed", "Failure share"],
        rows.map((row) => [row.label, count(row.stats.turns), count(row.stats.turns_failed), share(row.stats.failure_rate)])),
      notShown(hidden, "provider and model pair", "provider and model pairs", "reporting ids"),
      rows.some((row) => row.uncatalogued) ? el("p", { class: "note", text: UNCATALOGUED }) : null));
  }
  fill("models-body", parts);
}

function measureCells(measure) {
  return [
    measure.newest.rate === null ? "–" : `${share(measure.newest.rate)} (${count(measure.newest.events)} of ${count(measure.newest.total)})`,
    measure.previous.rate === null ? "–" : `${share(measure.previous.rate)} (${count(measure.previous.events)} of ${count(measure.previous.total)})`,
    measure.difference === null ? "–" : points(measure.difference),
    el("span", { class: "verdict", "data-verdict": measure.verdict, text: VERDICT_WORD[measure.verdict] }),
  ];
}

function renderReleases(data) {
  const release = data.release;
  const signal = release.legacy;
  const parts = [];
  if (release.status === "compared") {
    fill("releases-sub", `${release.newest} against ${release.previous}, over the ${data.period.days} days shown`);
    parts.push(table(null, ["Measure", release.newest, release.previous, "Difference", "Verdict"], release.measures.map((measure) => [measure.label, ...measureCells(measure)])));
    parts.push(el("p", { class: "note" }, "A verdict needs 200 observations on each side and a difference that is both statistically clear and large enough to matter. Early adopters differ from everyone else. ", info("release_comparison", "Release comparison")));
  } else {
    fill("releases-sub", signal?.status === "compared" ? "Legacy signal only" : "Nothing to compare yet");
    parts.push(empty(release.reason));
    if (signal?.status === "compared") {
      parts.push(block(el("span", {}, "Session exits by release (legacy) ", info("legacy_release_signal", "Release signal from session exits")),
        table(`${windowText(signal.window)}. Sampled estimates from legacy rows; a session exit is a coarse stand-in for turn outcomes.`, ["Measure", signal.newest, signal.previous, "Difference", "Verdict"], [[signal.measure.label, ...measureCells(signal.measure)]])));
    }
  }
  if (release.version_mix_7d.length > 0) {
    const [rows, hidden] = split(release.version_mix_7d, (row) => suppressed(row.share));
    parts.push(block("Versions in use, last 7 days",
      el("div", { class: "rows" }, rows.map((row) => rowbar({ name: row.label, part: row.share ?? 0, cls: "soft", text: share(row.share), sub: `${count(row.reports)} device-days` }))),
      notShown(hidden, "version", "versions")));
  } else if (data.legacy.versions) {
    const [rows, hidden] = split(data.legacy.versions.rows, (row) => suppressed(row.ids));
    const top = Math.max(1, ...rows.map((row) => row.ids));
    parts.push(block(el("span", {}, `Versions in use, interactive terminal, ${windowText(data.legacy.versions.window)} (legacy) `, info("legacy_version_mix", "Version mix")),
      rows.length === 0 ? empty("No version was reported by 20 or more rotating ids in the period.") : el("div", { class: "rows" }, rows.slice(0, 12).map((row) => rowbar({ name: row.label, part: row.ids / top, cls: "legacy", text: count(row.ids), sub: `ids, ${count(row.starts)} starts` }))),
      rows.length > 12 ? el("p", { class: "note", text: `${count(rows.length - 12)} less-used versions are not listed.` }) : null,
      notShown(hidden, "version", "versions", "reporting ids"),
      el("p", { class: "note", text: "Rotating ids and estimated starts on stamped release builds. An id can appear under more than one version." })));
  }
  fill("releases-body", parts);
}

function reasonsTable(reasons) {
  const [rows, hidden] = split(reasons, (reason) => suppressed(reason.count));
  return [
    rows.length > 0 ? table("Reasons given with no", ["Reason", "Answers"], rows.map((reason) => [reason.label, count(reason.count)])) : null,
    hidden > 0 ? el("p", { class: "note", text: "Only reasons with at least 20 answers are shown." }) : null,
  ];
}

function renderFeedback(data) {
  const feedback = data.feedback;
  if (!feedback.available) {
    fill("feedback-sub", "No answers yet");
    fill("feedback-body", empty("No feedback prompts have been answered. The prompts ship with the next client release, are optional, and never attach conversation content."));
    return;
  }
  fill("feedback-sub", `${count(feedback.shown)} prompts shown. Answers come from people who chose to respond.`);
  const classes = { yes: "good", no: "bad", skip: "c2", ignored: "neutral", never_ask: "c3" };
  const words = { yes: "Yes", no: "No", skip: "Skipped", ignored: "Ignored", never_ask: "Never ask again" };
  fill("feedback-body",
    el("div", { class: "grid3" }, feedback.prompts.map((prompt) => block(prompt.label,
      suppressed(prompt) ? el("p", { class: "note", text: "Fewer than 20 reports in this period." }) : [
        stackbar(Object.keys(words).map((answer) => ({ label: words[answer], value: prompt.answers[answer], cls: classes[answer] })), prompt.label),
        el("p", { class: "note", text: `n = ${count(prompt.shown)} shown, ${count(prompt.answered)} answered yes or no (${share(prompt.response_rate, prompt.shown)}). Of those, ${share(prompt.yes_share_of_answered, prompt.answered)} said yes.` }),
        reasonsTable(prompt.reasons),
      ]))),
    legend(Object.keys(words).map((answer) => [`swatch ${classes[answer]}`, words[answer]])),
    el("p", { class: "note" }, "No free text is collected. ", info("feedback", "Feedback answers")),
  );
}

function renderTrust(data) {
  const trust = data.trust;
  $("trust-word").textContent = `Telemetry trust: ${STATE_WORD[trust.grade]}`;
  $("trust-link").querySelector(".state").dataset.state = trust.grade;
  fill("trust-sub", "A checklist with thresholds, not a score");
  fill("trust-body",
    el("div", {},
      el("p", { class: "grade" }, el("span", { class: "state", "data-state": trust.grade, "aria-hidden": "true" }), `Overall: ${STATE_WORD[trust.grade]}`, info("trust_grade", "Telemetry trust")),
      el("p", { class: "note", text: trust.blockers.length > 0 ? `Because ${trust.blockers.join("; ")}. ${trust.rule}` : trust.rule })),
    el("div", { class: "checklist", role: "list" }, trust.items.map((item) =>
      el("div", { class: "check", role: "listitem" },
        el("span", { class: "state", "data-state": item.status, "aria-hidden": "true" }),
        el("div", { class: "what" }, item.label, " ", item.metric ? info(item.metric, item.label) : null, el("small", { text: `${STATE_WORD[item.status]}${item.graded ? "" : ", not counted in the grade"}` })),
        el("div", { class: "measured", text: item.display }),
        el("div", { class: "why" }, item.detail, " ", item.threshold),
      ))),
  );
}

function render(data) {
  $("through").textContent = `Data through ${fullDay(data.data_through)} UTC, ${data.period.days} days shown against the ${data.period.days} before`;
  renderDefinitions(data.catalog);
  renderWeek(data);
  renderUsage(data);
  renderRetention(data);
  renderActivation(data);
  renderSurfaces(data);
  renderFeatures(data);
  renderReliability(data);
  renderModels(data);
  renderReleases(data);
  renderFeedback(data);
  renderTrust(data);
  const exact = data.sources.exact;
  const legacy = data.sources.legacy;
  fill("foot", el("p", { text: `Generated ${data.generated_at.replace("T", " ").slice(0, 16)} UTC. ${data.suppression.rule} Exact totals: ${exact.available ? (exact.has_data ? `through ${exact.latest_day}` : "store reachable, no reports yet") : "not available"}. Legacy rows: ${legacy.available ? `through ${legacy.latest_day ?? "–"}${legacy.failed.length > 0 ? `, ${legacy.failed.length} queries failed` : ""}` : "not available"}. Nothing here is fetched from a third party, and no id is ever shown.` }), el("p", { text: data.suppression.why }));
}

let request = 0;

async function load(days) {
  const main = $("main");
  const mine = (request += 1);
  main.setAttribute("aria-busy", "true");
  try {
    const response = await fetch(`/api/v2/overview?days=${days}`, { headers: { accept: "application/json" } });
    if (!response.ok) throw new Error(response.status === 403 ? "Access denied (403). Sign in through Cloudflare Access and reload." : response.status === 503 ? "The stats Worker is not configured yet (503)." : `The totals could not be loaded (${response.status}).`);
    const data = await response.json();
    if (mine !== request) return;
    render(data);
    main.setAttribute("aria-busy", "false");
  } catch (error) {
    if (mine !== request) return;
    $("through").textContent = "Could not load the totals";
    fill("week-body", empty(`${error.message} Nothing is shown rather than something out of date.`));
    main.setAttribute("aria-busy", "false");
  }
}

function setTheme(theme) {
  document.documentElement.setAttribute("data-theme", theme);
  const toggle = $("theme-toggle");
  toggle.textContent = theme === "dark" ? "Light" : "Dark";
  toggle.setAttribute("aria-label", `Switch to ${theme === "dark" ? "light" : "dark"} appearance`);
  try {
    localStorage.setItem("cw-stats-theme", theme);
  } catch {
    return;
  }
}

function start() {
  const params = new URLSearchParams(location.search);
  const initial = ["7", "28", "90"].includes(params.get("days")) ? params.get("days") : "28";
  if (params.get("theme") === "light" || params.get("theme") === "dark") document.documentElement.setAttribute("data-theme", params.get("theme"));
  for (const input of document.querySelectorAll('#period input[name="days"]')) {
    input.checked = input.value === initial;
    input.addEventListener("change", () => {
      if (input.checked) load(Number(input.value));
    });
  }
  const theme = document.documentElement.getAttribute("data-theme") === "light" ? "light" : "dark";
  $("theme-toggle").textContent = theme === "dark" ? "Light" : "Dark";
  $("theme-toggle").addEventListener("click", () => setTheme(document.documentElement.getAttribute("data-theme") === "dark" ? "light" : "dark"));
  $("definitions-open").addEventListener("click", () => openDefinitions(null));
  $("definitions-close").addEventListener("click", () => $("definitions").close());
  $("definitions").addEventListener("click", (event) => {
    if (event.target === $("definitions")) $("definitions").close();
  });
  load(Number(initial));
}

start();
