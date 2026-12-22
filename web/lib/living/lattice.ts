import CELLS from "@/data/whale-lattice.json";

export interface LatticeDot {
  x: number;
  y: number;
  pouch: boolean;
  along: number;
  depth: number;
}

interface Grid {
  pitch: number;
  x: number;
  y: number;
  rows: readonly string[];
}

const HALF = CELLS.size / 2;
const TURN = Math.PI * 2;
const HUB = { x: -0.02, y: -0.05 };
const FLUKE = 1.2;
const DEEPEST = 5;

export function alongBody(x: number, y: number): number {
  const angle = Math.atan2(HUB.x - x, HUB.y - y) + FLUKE;
  return ((angle % TURN) + TURN) % TURN / TURN;
}

function depths(rows: readonly string[]): Map<string, number> {
  const filled = new Set<string>();
  rows.forEach((line, row) => Array.from(line).forEach((cell, column) => cell === "." || filled.add(`${column},${row}`)));
  const found = new Map<string, number>();
  let layer = filled;
  for (let level = 0; layer.size > 0; level++) {
    const inner = new Set<string>();
    for (const key of layer) {
      const [column, row] = key.split(",").map(Number);
      const held = [`${column - 1},${row}`, `${column + 1},${row}`, `${column},${row - 1}`, `${column},${row + 1}`].every((next) => layer.has(next));
      if (held) inner.add(key);
      else found.set(key, level);
    }
    layer = inner;
  }
  return found;
}

function read({ pitch, x, y, rows }: Grid): LatticeDot[] {
  const level = depths(rows);
  return rows
    .flatMap((line, row) =>
      Array.from(line).flatMap((cell, column) => {
        if (cell === ".") return [];
        const px = (x + column * pitch) / HALF - 1;
        const py = (y + row * pitch) / HALF - 1;
        return [{ x: px, y: py, pouch: cell === "o", along: alongBody(px, py), depth: Math.min(level.get(`${column},${row}`) ?? 0, DEEPEST) / DEEPEST }];
      }),
    )
    .sort((left, right) => left.along - right.along);
}

export const BODY = read(CELLS.body);
export const BODY_PITCH = CELLS.body.pitch / HALF;
export const POD = read(CELLS.pod);
export const POD_PITCH = CELLS.pod.pitch / HALF;
export const CROWD = read(CELLS.crowd);
export const CROWD_PITCH = CELLS.crowd.pitch / HALF;
export const DOTS = BODY.length;
