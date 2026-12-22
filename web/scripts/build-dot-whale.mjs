#!/usr/bin/env node
import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { join } from "node:path";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
const BODY = 1000;
const POD = 333;
const WALL = JSON.parse(readFileSync(join(ROOT, "..", "docs", "contributors.json"), "utf8"));
const LOGINS = new Set(WALL.people.map(({ login }) => login.toLowerCase()));
const CROWD = LOGINS.size + WALL.unlinked_commit_names.filter((name) => !LOGINS.has(name.toLowerCase())).length;
const OUT_LATTICE = join(ROOT, "data", "whale-lattice.json");
const OUT_BODY = join(ROOT, "public", "brand", "whale-dots.svg");

function rings(d) {
  const tokens = d.match(/[a-zA-Z]|-?\d*\.?\d+(?:e-?\d+)?/g);
  const out = [];
  let ring = [];
  let at = 0;
  let command = "";
  let x = 0;
  let y = 0;
  const next = () => Number(tokens[at++]);
  while (at < tokens.length) {
    if (/[a-zA-Z]/.test(tokens[at])) command = tokens[at++];
    if (command === "M") {
      if (ring.length) out.push(ring);
      [x, y] = [next(), next()];
      ring = [[x, y]];
      command = "L";
    } else if (command === "L") {
      [x, y] = [next(), next()];
      ring.push([x, y]);
    } else if (command === "C") {
      const [x1, y1, x2, y2, x3, y3] = [next(), next(), next(), next(), next(), next()];
      for (let step = 1; step <= 8; step++) {
        const t = step / 8;
        const u = 1 - t;
        ring.push([
          u ** 3 * x + 3 * u * u * t * x1 + 3 * u * t * t * x2 + t ** 3 * x3,
          u ** 3 * y + 3 * u * u * t * y1 + 3 * u * t * t * y2 + t ** 3 * y3,
        ]);
      }
      [x, y] = [x3, y3];
    } else if (command === "Z" || command === "z") {
      if (ring.length) out.push(ring);
      ring = [];
    } else throw new Error(`unsupported path command ${command}`);
  }
  if (ring.length) out.push(ring);
  return out;
}

function inside(shape, px, py) {
  let hit = false;
  for (const ring of shape) {
    for (let i = 0, j = ring.length - 1; i < ring.length; j = i++) {
      const [xi, yi] = ring[i];
      const [xj, yj] = ring[j];
      if (yi > py !== yj > py && px < ((xj - xi) * (py - yi)) / (yj - yi) + xi) hit = !hit;
    }
  }
  return hit;
}

function lattice(shape, pitch, dx = 0, dy = 0) {
  const points = [];
  for (let y = dy; y <= 512; y += pitch) {
    const crossings = [];
    for (const ring of shape) {
      for (let i = 0, j = ring.length - 1; i < ring.length; j = i++) {
        const [xi, yi] = ring[i];
        const [xj, yj] = ring[j];
        if (yi > y !== yj > y) crossings.push(((xj - xi) * (y - yi)) / (yj - yi) + xi);
      }
    }
    crossings.sort((left, right) => left - right);
    for (let pair = 0; pair + 1 < crossings.length; pair += 2) {
      for (let column = Math.ceil((crossings[pair] - dx) / pitch); dx + column * pitch < crossings[pair + 1]; column++) points.push([dx + column * pitch, y]);
    }
  }
  return points;
}

function area(shape) {
  return shape.reduce((sum, ring) => sum + Math.abs(ring.reduce((twice, [x, y], i) => {
    const [px, py] = ring[(i || ring.length) - 1];
    return twice + px * y - x * py;
  }, 0) / 2), 0);
}

function exactly(count) {
  const ideal = Math.sqrt(area([outline]) / (count + 1));
  for (let step = 0; step < 200; step++) {
    const pitch = ideal * (1 + (step % 2 ? 1 : -1) * Math.ceil(step / 2) * 0.001);
    for (const [right, down] of NUDGES) {
      const x = EYE[0] + right;
      const y = EYE[1] + down;
      const dx = x % pitch;
      const dy = y % pitch;
      const points = lattice([outline], pitch, dx, dy).filter(([px, py]) => Math.hypot(px - x, py - y) > pitch / 2);
      if (points.length === count) return { pitch, dx, dy, points };
    }
  }
  throw new Error(`no lattice holds ${count} dots`);
}

const mark = readFileSync(join(ROOT, "public", "brand", "mark.svg"), "utf8");
const [outline, pouch, eye] = [...mark.matchAll(/\sd="([^"]+)"/g)].flatMap((match) => rings(match[1]));
const middle = (axis) => (Math.min(...eye.map((point) => point[axis])) + Math.max(...eye.map((point) => point[axis]))) / 2;
const EYE = [middle(0), middle(1)];
const NUDGES = [0, 1, -1, 2, -2].flatMap((right) => [0, 1, -1, 2, -2].map((down) => [right, down])).sort((left, right) => Math.hypot(...left) - Math.hypot(...right));
const inPouch = ([x, y]) => inside([pouch], x, y);
const round = (value) => Math.round(value * 10) / 10;
const exact = (value) => Math.round(value * 1000) / 1000;

function rows({ pitch, dx, dy, points }) {
  const grid = [];
  for (const dot of points) {
    const column = Math.round((dot[0] - dx) / pitch);
    const row = Math.round((dot[1] - dy) / pitch);
    grid[row] ??= [];
    grid[row][column] = inPouch(dot) ? "o" : "#";
  }
  return Array.from(grid, (row) => Array.from(row ?? [], (cell) => cell ?? ".").join(""));
}

function drawing(found) {
  const { pitch, dx, dy } = found;
  const runs = { "#": "", o: "" };
  rows(found).forEach((line, row) => {
    for (const run of line.matchAll(/#+|o+/g)) {
      runs[run[0][0]] += `M${round(dx + run.index * pitch)} ${round(dy + row * pitch)}h${exact((run[0].length - 1) * pitch + 0.01)}`;
    }
  });
  const stroke = `fill="none" stroke="#000" stroke-width="${round(pitch * 0.72)}" stroke-linecap="round" stroke-dasharray="0 ${exact(pitch)}"`;
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512"><g ${stroke}><path d="${runs["#"]}"/><path opacity=".5" d="${runs.o}"/></g></svg>\n`;
}

const grid = (found) => ({ pitch: exact(found.pitch), x: exact(found.dx), y: exact(found.dy), rows: rows(found) });
const body = exactly(BODY);
const pod = exactly(POD);
const crowd = exactly(CROWD);
const cells = `${JSON.stringify({ source: "public/brand/mark.svg", size: 512, body: grid(body), pod: grid(pod), crowd: grid(crowd) }, null, 1)}\n`;

const outputs = [[OUT_LATTICE, cells], [OUT_BODY, drawing(body)]];
if (process.argv.includes("--check")) {
  const stale = outputs.filter(([path, text]) => readFileSync(path, "utf8") !== text).map(([path]) => path);
  if (stale.length) {
    console.error(`[dot-whale] stale: ${stale.join(", ")}. Run npm run media:whale`);
    process.exit(1);
  }
} else for (const [path, text] of outputs) writeFileSync(path, text);
console.log(`[dot-whale] ${body.points.length} body dots at pitch ${body.pitch.toFixed(2)}, ${pod.points.length} pod dots at pitch ${pod.pitch.toFixed(2)}, ${crowd.points.length} contributors at pitch ${crowd.pitch.toFixed(2)}`);
