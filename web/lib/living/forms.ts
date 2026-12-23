import { BODY, BODY_PITCH, CROWD, CROWD_PITCH, DOTS, POD, POD_PITCH } from "./lattice";
import type { Spring } from "./spring";

export const STEPS = ["whale", "reading", "searching", "editing", "running", "delegating"] as const;
export type StepForm = (typeof STEPS)[number];
export const GUIDE = ["model", "computer", "undo", "roles"] as const;
export type GuideForm = (typeof GUIDE)[number];
export type Form = StepForm | GuideForm | "surface" | "people";

export const TONE = { deep: 0, mid: 1, light: 2, foam: 3, mint: 4, lilac: 5, rose: 6 } as const;

export interface Dot {
  x: number;
  y: number;
  z: number;
  size: number;
  tone: number;
  alpha: number;
  shine: number;
}

export const SPRINGS: Record<Form, Spring> = {
  whale: { pull: 4, damping: 0.86 },
  surface: { pull: 4.4, damping: 0.92 },
  reading: { pull: 5, damping: 0.88 },
  searching: { pull: 5, damping: 0.88 },
  editing: { pull: 5, damping: 0.88 },
  running: { pull: 5, damping: 0.88 },
  delegating: { pull: 4.6, damping: 0.88 },
  model: { pull: 4.6, damping: 0.88 },
  computer: { pull: 5, damping: 0.9 },
  undo: { pull: 5, damping: 0.9 },
  roles: { pull: 4.6, damping: 0.88 },
  people: { pull: 4.4, damping: 0.88 },
};

const TURN = Math.PI * 2;
const GOLDEN = 0.6180339887498949;
const PLASTIC = 0.7548776662466927;
const fract = (value: number) => value - Math.floor(value);
const smooth = (from: number, to: number, value: number) => {
  const t = Math.min(1, Math.max(0, (value - from) / (to - from)));
  return t * t * (3 - 2 * t);
};
const bell = (value: number) => Math.exp(-value * value);
const noise = (index: number, salt: number) => fract(Math.sin(index * 91.173 + salt * 37.719) * 24634.6345);

export const GRAIN = Float32Array.from({ length: DOTS }, (_, index) => noise(index + 1, 1));

function tilt(out: Dot, angle: number): void {
  const cos = Math.cos(angle);
  const sin = Math.sin(angle);
  const { y, z } = out;
  out.y = y * cos - z * sin;
  out.z = y * sin + z * cos;
}

function yaw(out: Dot, angle: number): void {
  const cos = Math.cos(angle);
  const sin = Math.sin(angle);
  const { x, z } = out;
  out.x = x * cos + z * sin;
  out.z = z * cos - x * sin;
}

function swim(out: Dot, dot: (typeof BODY)[number], pitch: number, time: number, live: number): void {
  const tail = (1 - dot.along) ** 2;
  const curl = Math.sin(time * 1.7 - dot.along * 3.4);
  const reach = 1 + (0.055 * tail + 0.006) * curl * live;
  const turn = 0.085 * tail * Math.cos(time * 1.7 - dot.along * 3.4) * live;
  const cos = Math.cos(turn);
  const sin = Math.sin(turn);
  const breath = dot.pouch ? 0.014 * Math.sin(time * 0.95) * live : 0;
  const x = dot.x * reach;
  const y = dot.y * reach;
  const glint = bell((dot.along - fract(time * 0.13 + 0.05) * 1.7) * 8) * live;
  out.x = x * cos - y * sin + breath;
  out.y = x * sin + y * cos + breath + 0.016 * Math.sin(time * 0.8) * live;
  out.z = 0.24 * dot.depth + 0.1 * tail * curl * live;
  out.size = pitch * 0.36 * (1 + 0.2 * glint);
  out.shine = 0.62 * glint;
  out.alpha = 0.94;
  out.tone = dot.pouch ? TONE.mint : Math.min(TONE.light, Math.max(0, 1.15 - 0.95 * (dot.x + dot.y) - 0.55 * dot.depth) * 0.9);
}

interface Mark {
  x: number;
  y: number;
  part: number;
  u: number;
  v: number;
}

function trace(points: readonly (readonly [number, number])[], count: number): { x: number; y: number }[] {
  const lengths = points.slice(1).map(([x, y], index) => Math.hypot(x - points[index][0], y - points[index][1]));
  const total = lengths.reduce((sum, length) => sum + length, 0);
  return Array.from({ length: count }, (_, index) => {
    let left = (index / count) * total;
    let edge = 0;
    while (edge < lengths.length - 1 && left > lengths[edge]) left -= lengths[edge++];
    const t = left / lengths[edge];
    const [x0, y0] = points[edge];
    const [x1, y1] = points[edge + 1];
    return { x: x0 + (x1 - x0) * t, y: y0 + (y1 - y0) * t };
  });
}

const LANES = 4;
const RINGS = 5;
const STRANDS = 2;
const WAKES = 4;
const WAKE_ARC = 1.12;

const CORE = 380;
const HELPERS = 3;
const HELPER = 150;
const TEAM = Array.from({ length: DOTS }, (_, index) => {
  const count = index < CORE ? CORE : HELPER;
  const inside = index < CORE ? index : (index - CORE) % HELPER;
  const y = 1 - (2 * (inside + 0.5)) / count;
  const ring = Math.sqrt(1 - y * y);
  const spin = inside * GOLDEN * TURN;
  return {
    x: ring * Math.cos(spin),
    y,
    z: ring * Math.sin(spin),
    part: index < CORE ? 0 : index < CORE + HELPERS * HELPER ? 1 : 2,
    helper: index < CORE ? 0 : index < CORE + HELPERS * HELPER ? Math.floor((index - CORE) / HELPER) : index % HELPERS,
  };
});

const SMALL = POD.length;
const small = (index: number) => (index % 3 === 0 && index / 3 < SMALL ? index / 3 : -1);
const others = Array.from({ length: DOTS }, (_, index) => index).filter((index) => small(index) < 0);
const ORDER = new Int16Array(DOTS).fill(-1);
others.forEach((index, order) => {
  ORDER[index] = order;
});

function smallWhale(out: Dot, dot: number, scale: number, y: number, time: number, live: number): void {
  swim(out, POD[dot], POD_PITCH, time, live);
  out.x *= scale;
  out.y = out.y * scale + y;
  out.z *= scale;
  out.size *= scale;
}

const MODEL_LANES = 6;
const MODEL_SIDES = [0, 3, 6, 4] as const;
const MODEL_TURN = 4.2;
const MODEL_RING = others.length / MODEL_LANES;

const outline = (sides: number, angle: number) => (sides === 0 ? 1 : 1 + (0.34 / sides) * Math.cos(sides * angle));

const UNDO_BEAT = 6.4;
const UNDO_BLOCKS = 5;
const UNDO_KEPT = 2;
const UNDO_SIDE = 10;
const UNDO_STEP = 0.38;
const UNDO_ROW = 0.42;
const UNDO_CELLS = UNDO_BLOCKS * UNDO_SIDE * UNDO_SIDE;
const HEAD_ROWS = 14;
const HEAD = (HEAD_ROWS * (HEAD_ROWS + 1)) / 2;
const ARC_LANES = 5;
const ARC = (DOTS - UNDO_CELLS - HEAD) / ARC_LANES;
const UNDO_FROM = (UNDO_BLOCKS - 1) / 2;
const UNDO_TO = UNDO_KEPT - 1 - UNDO_FROM;
const ARROW = (() => {
  const middle = ((UNDO_FROM + UNDO_TO) / 2) * UNDO_STEP;
  const reach = ((UNDO_FROM - UNDO_TO) / 2) * UNDO_STEP;
  const marks: Mark[] = Array.from({ length: ARC * ARC_LANES }, (_, index) => {
    const lane = (index % ARC_LANES) - (ARC_LANES - 1) / 2;
    const u = Math.floor(index / ARC_LANES) / (ARC - 1);
    const angle = u * Math.PI;
    return { x: middle + (reach + lane * 0.026) * Math.cos(angle), y: -0.04 - (reach + lane * 0.026) * Math.sin(angle), part: 0, u: u * 0.86, v: lane };
  });
  for (let row = 0; row < HEAD_ROWS; row++) {
    for (let dot = 0; dot <= row; dot++) {
      marks.push({ x: UNDO_TO * UNDO_STEP + (dot - row / 2) * 0.024, y: 0.19 - row * 0.018, part: 1, u: 1 - (row / HEAD_ROWS) * 0.14, v: 0 });
    }
  }
  return marks;
})();

type Spot = { x: number; y: number };

function fill(shape: readonly (readonly [number, number])[], count: number): Spot[] {
  const inside = (x: number, y: number) => {
    let within = false;
    for (let at = 0, last = shape.length - 1; at < shape.length; last = at++) {
      const [x0, y0] = shape[at];
      const [x1, y1] = shape[last];
      if (y0 > y !== y1 > y && x < ((x1 - x0) * (y - y0)) / (y1 - y0) + x0) within = !within;
    }
    return within;
  };
  for (let pitch = 0.2; ; pitch *= 0.97) {
    const spots: Spot[] = [];
    for (let y = pitch / 2; y < 1.2; y += pitch) for (let x = pitch / 2; x < 1; x += pitch) if (inside(x, y)) spots.push({ x, y });
    if (spots.length >= count) return Array.from({ length: count }, (_, index) => spots[Math.floor((index * spots.length) / count)]);
  }
}

const APP_BEAT = 8.4;
const APP_BUTTONS = 3;
const APP_COLUMNS = 12;
const APP_ROWS = 8;
const APP_CELLS = APP_BUTTONS * APP_COLUMNS * APP_ROWS;
const APP_BUTTON_X = [-0.52, 0, 0.52] as const;
const APP_BUTTON_Y = 0.02;
const APP_REST = [0.5, 0.46] as const;
const APP_CORNERS = ([[0.82, -0.6, -0.25], [0.82, 0.34, 0], [-0.82, 0.34, 0.25], [-0.82, -0.6, 0.5]] as const).flatMap(([x, y, from]) =>
  Array.from({ length: 7 }, (_, index): readonly [number, number] => {
    const angle = (from + index / 24) * TURN;
    return [x + 0.1 * Math.cos(angle), y + 0.1 * Math.sin(angle)];
  }),
);
const APP_FRAME = trace([...APP_CORNERS, APP_CORNERS[0]], 230)
  .concat(trace([[-0.9, -0.48], [0.9, -0.48]], 76))
  .concat([-0.8, -0.7, -0.6].flatMap((x) => Array.from({ length: 8 }, (_, index) => ({ x: x + (index ? 0.026 * Math.cos((index / 7) * TURN) : 0), y: -0.59 + (index ? 0.026 * Math.sin((index / 7) * TURN) : 0) }))));
const POINTER = [[0, 0], [0, 1], [0.24, 0.78], [0.42, 1.16], [0.58, 1.09], [0.41, 0.72], [0.73, 0.72]] as const;
const APP_PRESS = 64;
const YOURS = 92;
const APP_POINTER = fill(POINTER, DOTS - APP_CELLS - APP_FRAME.length - APP_PRESS - YOURS);
const YOUR_POINTER = fill(POINTER, YOURS);
const pressAt = (button: number) => 0.2 + 0.22 * button;

const ROLE_X = [-0.68, 0, 0.68] as const;
const ROLE_DOTS = 180;
const ROLE_Y = 0.52;
const ROLES = [
  trace([[0.05, 0.05], [0.24, 0.24]], 48).flatMap(({ x, y }, index) => [{ x: x + (index % 3 - 1) * 0.02, y: y - (index % 3 - 1) * 0.02 }]).concat(
    Array.from({ length: ROLE_DOTS - 48 }, (_, index) => {
      const lane = index % 3;
      const angle = (index / (ROLE_DOTS - 48)) * TURN;
      const radius = 0.13 + lane * 0.024;
      return { x: -0.05 + radius * Math.cos(angle), y: -0.05 + radius * Math.sin(angle) };
    }),
  ),
  Array.from({ length: ROLE_DOTS }, (_, index) => {
    const lane = (index % 5) - 2;
    const along = Math.floor(index / 5) / (ROLE_DOTS / 10 - 1);
    const upright = along > 1;
    const spot = ((along % (1 + 1 / (ROLE_DOTS / 10 - 1))) - 0.5) * 0.46;
    return upright ? { x: lane * 0.026, y: spot } : { x: spot, y: lane * 0.026 };
  }),
  trace([[-0.22, 0.02], [-0.07, 0.17], [0.23, -0.16]], ROLE_DOTS).map(({ x, y }, index) => ({ x: x + (index % 5 - 2) * 0.012, y: y + (index % 5 - 2) * 0.022 })),
];

export const personAt = (index: number) => {
  const person = Math.floor((index * CROWD.length) / DOTS);
  return Math.floor(((index + 1) * CROWD.length) / DOTS) > person ? person : -1;
};

export function place(form: Form, index: number, time: number, live: number, out: Dot): void {
  out.z = 0;
  out.shine = 0;
  switch (form) {
    case "whale":
      swim(out, BODY[index], BODY_PITCH, time, live);
      return;
    case "surface": {
      const u = (index / DOTS) * 2 - 1;
      const x = Math.sign(u) * Math.abs(u) ** 1.35;
      const lane = index % 5;
      const swell = bell(x * 1.5);
      out.x = x;
      out.y = 0.011 * lane + 0.055 * swell * Math.sin(Math.abs(x) * 15 - time * 2.6 + lane * 0.5);
      out.size = 0.0062 + 0.004 * swell;
      out.tone = lane === 0 ? TONE.foam : 2.4 - lane * 0.5;
      out.alpha = 0.95 - 0.6 * Math.abs(x);
      return;
    }
    case "reading": {
      const lane = index % LANES;
      const at = Math.floor(index / LANES);
      const u = at / (DOTS / LANES - 1);
      const edge = Math.sin(u * Math.PI) ** 0.35;
      const lit = bell((fract(u - time * 0.22 + lane * 0.21) - 0.5) * 5);
      const wave = u * 7.6 - time * 1.5 * (1 - lane * 0.1) + lane * 0.8;
      out.x = -0.92 + 1.84 * u;
      out.y = -0.54 + 0.36 * lane + 0.12 * Math.sin(wave) + ((at % 5) - 2) * (0.013 + 0.011 * lit) * edge;
      out.z = 0.16 * Math.cos(wave);
      out.size = 0.0118 + 0.0045 * lit;
      out.tone = lane === LANES - 1 ? TONE.mint : 0.7 + 0.35 * lane + 1.3 * lit;
      out.alpha = (0.55 + 0.45 * lit) * (0.35 + 0.65 * edge);
      yaw(out, 0.16 * Math.sin(time * 0.4) * live);
      return;
    }
    case "searching": {
      const ring = index % RINGS;
      const at = Math.floor(index / RINGS);
      const spread = fract(time * 0.13 + ring / RINGS);
      const angle = (at / (DOTS / RINGS)) * TURN;
      const radius = 0.1 + 0.86 * spread + ((at % 3) - 1) * 0.018;
      const near = 1 - spread;
      out.x = radius * Math.cos(angle);
      out.y = radius * Math.sin(angle);
      out.z = 0.16 * near * near * Math.cos(time * 1.6 - spread * 5) * live;
      out.size = 0.0115 + 0.005 * near;
      out.tone = spread < 0.5 ? TONE.light + near * 0.9 : TONE.mint;
      out.alpha = smooth(0, 0.16, spread) * (1 - smooth(0.7, 1, spread));
      tilt(out, 0.9);
      yaw(out, 0.16 * Math.sin(time * 0.33) * live);
      return;
    }
    case "editing": {
      const strand = index % STRANDS;
      const at = Math.floor(index / STRANDS);
      const u = at / (DOTS / STRANDS - 1);
      const angle = u * TURN * 1.6 + time * 0.95 + strand * Math.PI;
      const front = 0.5 + 0.5 * Math.cos(angle);
      const edge = Math.sin(u * Math.PI) ** 0.4;
      out.x = -0.88 + 1.76 * u;
      out.y = 0.46 * Math.sin(angle) - 0.18 * (u - 0.5) + ((at % 5) - 2) * (0.012 + 0.012 * front) * edge;
      out.z = 0.4 * Math.cos(angle);
      out.size = 0.0105 + 0.0055 * front;
      out.tone = strand === 0 ? TONE.mint : TONE.rose;
      out.alpha = (0.32 + 0.68 * front) * (0.4 + 0.6 * edge);
      return;
    }
    case "running": {
      const wake = index % WAKES;
      const at = Math.floor(index / WAKES);
      const drift = fract(time * 0.24 + wake / WAKES);
      const u = fract(at * GOLDEN) * 2 - 1;
      const reach = 0.3 + 0.56 * drift;
      const width = (0.19 - 0.13 * drift) * (1 - u * u);
      const angle = u * WAKE_ARC;
      out.x = 0.56 - 1.04 * drift + reach * (Math.cos(angle) - 1) * 0.9 + width * fract(at * PLASTIC);
      out.y = reach * Math.sin(angle);
      out.z = 0.12 * (1 - drift);
      out.size = 0.0145 - 0.003 * drift;
      out.tone = drift < 0.4 ? TONE.light - drift : drift < 0.7 ? TONE.mid : TONE.mint;
      out.alpha = smooth(0, 0.1, drift) * (1 - smooth(0.68, 1, drift));
      yaw(out, 0.2 * Math.sin(time * 0.37) * live);
      return;
    }
    case "delegating": {
      const mark = TEAM[index];
      const orbit = (mark.helper / HELPERS) * TURN + time * 0.34;
      const cx = 0.78 * Math.cos(orbit);
      const cy = 0.6 * Math.sin(orbit);
      const cz = 0.42 * Math.sin(orbit);
      const spin = time * (mark.part === 0 ? 0.5 : -0.9);
      const x = mark.x * Math.cos(spin) + mark.z * Math.sin(spin);
      const z = mark.z * Math.cos(spin) - mark.x * Math.sin(spin);
      const front = 0.5 + 0.5 * z;
      if (mark.part === 0) {
        const beat = 1 + 0.05 * Math.sin(time * 2.1) * live;
        out.x = 0.34 * beat * x;
        out.y = 0.34 * beat * mark.y;
        out.z = 0.34 * z;
        out.size = 0.01 + 0.009 * front;
        out.tone = front > 0.72 ? TONE.foam : front > 0.4 ? TONE.lilac : TONE.mid;
        out.alpha = 0.3 + 0.7 * front;
      } else if (mark.part === 1) {
        out.x = cx + 0.18 * x;
        out.y = cy + 0.18 * mark.y;
        out.z = cz + 0.18 * z;
        out.size = 0.009 + 0.008 * front;
        out.tone = front > 0.35 ? TONE.mint : TONE.mid;
        out.alpha = 0.35 + 0.65 * front;
      } else {
        const way = fract(GRAIN[index] + time * 0.42);
        const reach = 0.42 + 0.34 * way;
        out.x = cx * reach + 0.02 * mark.x;
        out.y = cy * reach + 0.02 * mark.y;
        out.z = cz * reach;
        out.size = 0.0105;
        out.tone = TONE.foam;
        out.alpha = Math.sin(way * Math.PI);
      }
      return;
    }
    case "model": {
      const dot = small(index);
      if (dot >= 0) {
        smallWhale(out, dot, 0.5, 0, time, live);
        return;
      }
      const order = ORDER[index];
      const lane = order % MODEL_LANES;
      const at = Math.floor(order / MODEL_LANES) / MODEL_RING;
      const turns = time / MODEL_TURN + 0.05 * (1 - Math.cos(at * TURN));
      const turn = Math.floor(turns);
      const change = smooth(0.74, 1, turns - turn);
      const angle = at * TURN + lane * 0.012 + time * 0.09;
      const from = outline(MODEL_SIDES[turn % MODEL_SIDES.length], angle);
      const to = outline(MODEL_SIDES[(turn + 1) % MODEL_SIDES.length], angle);
      const lift = Math.sin(change * Math.PI);
      const radius = (0.74 + lane * 0.034 + 0.05 * lift) * (from + (to - from) * change);
      out.x = radius * Math.cos(angle);
      out.y = radius * Math.sin(angle);
      out.z = 0.22 * lift;
      out.size = 0.0098 + 0.0012 * (MODEL_LANES - lane) + 0.004 * lift;
      out.tone = TONE.lilac;
      out.shine = 0.16 * lift;
      out.alpha = 0.42 + 0.11 * (MODEL_LANES - lane);
      return;
    }
    case "computer": {
      const beat = fract(time / APP_BEAT + 0.36);
      const over = 1 - smooth(0.92, 0.99, beat);
      let px: number = APP_REST[0];
      let py: number = APP_REST[1];
      let press = 0;
      let ring = 0;
      let at = 0;
      for (let button = 0; button < APP_BUTTONS; button++) {
        const when = pressAt(button);
        const reach = smooth(when - 0.15, when - 0.03, beat);
        px += (APP_BUTTON_X[button] + 0.02 - px) * reach;
        py += (APP_BUTTON_Y + 0.03 - py) * reach;
        press += bell((beat - when) * 42);
        const spread = (beat - when) / 0.11;
        if (spread > 0) {
          ring = Math.min(1, spread);
          at = button;
        }
      }
      const home = smooth(0.8, 0.94, beat);
      px += (APP_REST[0] - px) * home;
      py += (APP_REST[1] - py) * home;
      if (index < APP_CELLS) {
        const button = index % APP_BUTTONS;
        const cell = Math.floor(index / APP_BUTTONS);
        const done = smooth(pressAt(button), pressAt(button) + 0.03, beat) * over;
        const dip = bell((beat - pressAt(button)) * 42);
        out.x = APP_BUTTON_X[button] + ((cell % APP_COLUMNS) - (APP_COLUMNS - 1) / 2) * 0.034 * (1 - 0.06 * dip);
        out.y = APP_BUTTON_Y + (Math.floor(cell / APP_COLUMNS) - (APP_ROWS - 1) / 2) * 0.034 * (1 - 0.06 * dip);
        out.size = 0.0098 + 0.0036 * done;
        out.tone = done > 0.5 ? TONE.mint : TONE.light;
        out.alpha = 0.42 + 0.53 * done;
        return;
      }
      const frame = index - APP_CELLS;
      if (frame < APP_FRAME.length) {
        out.x = APP_FRAME[frame].x;
        out.y = APP_FRAME[frame].y;
        out.size = 0.0112;
        out.tone = TONE.mid + 0.3;
        out.alpha = 0.74;
        return;
      }
      const wave = frame - APP_FRAME.length;
      if (wave < APP_PRESS) {
        const angle = (wave / APP_PRESS) * TURN;
        const radius = 0.08 + 0.26 * ring;
        out.x = APP_BUTTON_X[at] + 0.02 + radius * Math.cos(angle);
        out.y = APP_BUTTON_Y + 0.03 + radius * Math.sin(angle);
        out.z = 0.1;
        out.size = 0.0098;
        out.tone = TONE.mint;
        out.alpha = Math.sin(ring * Math.PI);
        return;
      }
      const yours = wave - APP_PRESS;
      if (yours < YOURS) {
        const mark = YOUR_POINTER[yours];
        out.x = -0.5 + 0.34 * Math.sin(time * 0.62) + 0.2 * mark.x;
        out.y = 0.62 + 0.07 * Math.sin(time * 1.13 + 0.6) + 0.2 * mark.y;
        out.size = 0.0094;
        out.tone = TONE.light;
        out.alpha = 0.9;
        return;
      }
      const mark = APP_POINTER[yours - YOURS];
      const scale = 0.42 * (1 - 0.1 * press);
      out.x = px + mark.x * scale;
      out.y = py + mark.y * scale;
      out.z = 0.22;
      out.size = 0.0126;
      out.tone = TONE.deep + 0.5 * mark.y;
      out.shine = 0.25 * press;
      out.alpha = 1;
      return;
    }
    case "undo": {
      const beat = fract(time / UNDO_BEAT + 0.51);
      const drawn = smooth(0.42, 0.62, beat) * (1 - smooth(0.92, 1, beat));
      if (index < UNDO_CELLS) {
        const block = index % UNDO_BLOCKS;
        const cell = Math.floor(index / UNDO_BLOCKS);
        const turn = block - UNDO_KEPT;
        const back = UNDO_BLOCKS - 1 - block;
        const done = turn < 0 ? 1 : smooth(0.04 + 0.1 * turn, 0.14 + 0.1 * turn, beat) * (1 - smooth(0.6 + 0.06 * back, 0.7 + 0.06 * back, beat));
        out.x = (block - UNDO_FROM) * UNDO_STEP + ((cell % UNDO_SIDE) - (UNDO_SIDE - 1) / 2) * 0.029;
        out.y = UNDO_ROW + (Math.floor(cell / UNDO_SIDE) - (UNDO_SIDE - 1) / 2) * 0.029;
        out.size = 0.0072 + 0.0054 * done;
        out.tone = done > 0.5 ? TONE.mint : TONE.light;
        out.alpha = 0.42 + 0.53 * done;
        return;
      }
      const mark = ARROW[index - UNDO_CELLS];
      const lit = smooth(mark.u - 0.12, mark.u, drawn * 1.12 - 0.06);
      const pulse = bell((mark.u - drawn * 1.05) * 9) * Math.sin(drawn * Math.PI);
      out.x = mark.x;
      out.y = mark.y;
      out.size = 0.0082 + 0.0044 * lit + 0.003 * pulse;
      out.tone = 0.1 + 1.5 * mark.u;
      out.shine = 0.4 * pulse;
      out.alpha = 0.24 + 0.71 * lit;
      return;
    }
    case "roles": {
      const dot = small(index);
      if (dot >= 0) {
        smallWhale(out, dot, 0.46, -0.52, time, live);
        return;
      }
      const order = ORDER[index];
      const role = order % ROLE_X.length;
      const within = Math.floor(order / ROLE_X.length);
      if (within < ROLE_DOTS) {
        const mark = ROLES[role][within];
        const pulse = bell((fract(time * 0.3 - role / 3) - 0.5) * 6) * live;
        out.x = ROLE_X[role] + mark.x * (1 + 0.06 * pulse);
        out.y = ROLE_Y + mark.y * (1 + 0.06 * pulse) + 0.018 * Math.sin(time * 1.1 + role * 2.1) * live;
        out.z = 0.12 * pulse;
        out.size = 0.0116 + 0.0025 * pulse;
        out.tone = role === 2 ? TONE.mint : 0.6 + 0.8 * role;
        out.shine = 0.3 * pulse;
        out.alpha = 0.95;
        return;
      }
      const way = fract((within - ROLE_DOTS) / 42 + time * 0.12);
      const bend = way * way * (3 - 2 * way);
      out.x = ROLE_X[role] * bend;
      out.y = -0.06 + (ROLE_Y - 0.34 + 0.06) * way;
      out.size = 0.0092;
      out.tone = TONE.light;
      out.alpha = 0.8 * Math.sin(way * Math.PI);
      return;
    }
    case "people": {
      const person = personAt(index);
      const face = CROWD[Math.max(person, 0)];
      out.x = face.x;
      out.y = face.y;
      out.size = person < 0 ? 0 : CROWD_PITCH * 0.36;
      out.tone = face.pouch ? TONE.mint : TONE.mid;
      out.alpha = person < 0 ? 0 : 0.95;
      return;
    }
  }
}
