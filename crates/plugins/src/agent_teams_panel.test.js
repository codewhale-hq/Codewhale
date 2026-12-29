"use strict";
const assert = require("node:assert");
const fs = require("node:fs");

const source = fs.readFileSync(process.argv[2], "utf8");
const marker = "exports.apply = apply;";
assert.ok(source.includes(marker), "the panel bundle keeps its export marker");

let record;
const window = {
  __ModuleLoader__: {
    load: (loaded) => {
      record = loaded;
    },
  },
};
new Function("window", source.replace(marker, `${marker} exports.TeamSection = TeamSection;`))(window);

const element = (type, props) => ({ type, props: props ?? {} });
const react = {
  Fragment: "fragment",
  createElement: (type, props, ...children) => element(type, { ...props, children }),
  useState: (initial) => [typeof initial === "function" ? initial() : initial, () => {}],
  useMemo: (make) => make(),
  useCallback: (callback) => callback,
  useRef: (current) => ({ current }),
  useEffect: () => {},
  useLayoutEffect: () => {},
};
const modules = {
  react,
  "react/jsx-runtime": { jsx: element, jsxs: element, Fragment: "fragment" },
  "@deepseek-ai/dsh-client-ui-primitives": { Modal: "modal" },
};
const { TeamSection } = record.factory((id) => modules[id]);

function read(node, words = []) {
  if (Array.isArray(node)) {
    for (const child of node) read(child, words);
  } else if (typeof node === "string" || typeof node === "number") {
    words.push(String(node));
  } else if (node && typeof node === "object" && node.type !== "modal") {
    if (typeof node.type === "function") {
      read(node.type(node.props), words);
    } else {
      if (node.props["aria-label"]) words.push(node.props["aria-label"]);
      read(node.props.children, words);
    }
  }
  return words;
}

function panel(props, team = {}) {
  const task = {
    id: "T1",
    subject: "Write the report",
    description: "",
    status: "in_progress",
    state: "running",
    assignee: "captain",
    model: "",
    dependencies: [],
    depth: 0,
  };
  return read(
    element(TeamSection, {
      t: (key) => key,
      onNavigate: () => {},
      team: {
        teamId: "team-1",
        name: "Report team",
        captainSessionId: "session-1",
        phase: "running",
        members: [],
        tasks: [task],
        messageCount: 0,
        captainInbox: [],
        ...team,
      },
      ...props,
    }),
  );
}

const running = ["task.runningAria", "task.status.inProgress", "task.summary.running", "captain.state.takeover"];

const live = panel({});
assert.ok(live.includes("task.runningAria"), live.join(" | "));
assert.ok(live.includes("task.status.inProgress"), live.join(" | "));

for (const workspace of [false, true]) {
  const archived = panel({ historic: true, workspace });
  for (const word of running) assert.ok(!archived.includes(word), `${word}: ${archived.join(" | ")}`);
  assert.ok(archived.includes("team.ended"), archived.join(" | "));
}

const discarded = panel({ historic: true }, { phase: "staged" });
for (const word of running) assert.ok(!discarded.includes(word), `${word}: ${discarded.join(" | ")}`);
assert.ok(discarded.includes("team.discarded"), discarded.join(" | "));
