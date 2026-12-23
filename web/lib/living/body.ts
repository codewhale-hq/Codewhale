import { BODY, DOTS } from "./lattice";
import { type Dot, type Form, GRAIN, place, SPRINGS } from "./forms";
import { type Motion, springStep } from "./spring";

export interface Spot {
  x: number;
  y: number;
  dx: number;
  dy: number;
}

export interface Box {
  x: number;
  y: number;
  half: number;
  lift: number;
  grain: number;
}

export type Palette = readonly (readonly [number, number, number])[];

export interface Scene {
  form: Form;
  spot: Spot;
  box: Box;
  palette: Palette;
  glow: number;
}

export interface Move {
  scene: Scene;
  after: number;
}

export interface Stir {
  x: number;
  y: number;
  vx: number;
  vy: number;
  strength: number;
}

export interface Look {
  yaw: number;
  pitch: number;
}

const WAVE = 0.7;
const SCATTER = 0.2;
export const GATHERED = WAVE + SCATTER;
const SETTLE = 2.6;
const REACH = 96;
const FIELDS = 8;
const JUMP = 0.2;

export class Body {
  readonly drawn = new Float32Array(DOTS * FIELDS);
  private readonly motion = new Float32Array(DOTS * 6);
  private readonly tint = new Float32Array(DOTS * 6);
  private readonly goal = new Float32Array(DOTS * 2);
  private readonly step = new Int16Array(DOTS).fill(-1);
  private readonly scenes: Scene[];
  private moves: readonly Move[] = [];
  private started = 0;
  private readonly dot: Dot = { x: 0, y: 0, z: 0, size: 0, tone: 0, alpha: 0, shine: 0 };
  private readonly out: Motion = { offset: 0, speed: 0 };
  left = 0;
  top = 0;
  right = 0;
  bottom = 0;

  constructor(scene: Scene) {
    this.scenes = Array.from({ length: DOTS }, () => scene);
  }

  go(moves: readonly Move[], now: number): void {
    this.moves = moves;
    this.started = now;
    this.step.fill(-1);
  }

  settled(now: number): boolean {
    const last = this.moves.at(-1);
    return !last || now > this.started + last.after + GATHERED + SETTLE;
  }

  carry(): void {
    this.top = Infinity;
    this.bottom = -Infinity;
    for (let index = 0; index < DOTS; index++) {
      const { dx, dy } = this.scenes[index].spot;
      this.motion[index * 6] += dx;
      this.motion[index * 6 + 1] += dy;
      this.goal[index * 2] += dx;
      this.goal[index * 2 + 1] += dy;
      this.top = Math.min(this.top, this.motion[index * 6 + 1]);
      this.bottom = Math.max(this.bottom, this.motion[index * 6 + 1]);
    }
  }

  shift(dx: number, dy: number): void {
    for (let index = 0; index < DOTS; index++) {
      this.motion[index * 6] += dx;
      this.motion[index * 6 + 1] += dy;
    }
  }

  push(dy: number): void {
    for (let index = 0; index < DOTS; index++) this.motion[index * 6 + 4] += dy * (0.35 + 0.9 * GRAIN[index]);
  }

  snap(scene: Scene, time: number, live: number): void {
    this.moves = [];
    this.scenes.fill(scene);
    this.advance(time, time, 0, live, { yaw: 0, pitch: 0 }, null, true);
  }

  advance(now: number, time: number, dt: number, live: number, look: Look, stir: Stir | null, snap = false): void {
    const { motion, tint, goal, drawn, dot, out, moves, step, scenes } = this;
    const cosYaw = Math.cos(look.yaw);
    const sinYaw = Math.sin(look.yaw);
    const cosPitch = Math.cos(look.pitch);
    const sinPitch = Math.sin(look.pitch);
    const stroke = Math.min(dt, 0.05);
    const ease = snap ? 1 : 1 - Math.exp(-dt * 7);
    this.left = this.top = Infinity;
    this.right = this.bottom = -Infinity;

    for (let index = 0; index < DOTS; index++) {
      const at = index * 6;
      let freed = false;
      while (step[index] + 1 < moves.length && now >= this.started + moves[step[index] + 1].after + BODY[index].along * WAVE + GRAIN[index] * SCATTER) {
        step[index]++;
        scenes[index] = moves[step[index]].scene;
        freed = true;
      }
      const scene = scenes[index];
      place(scene.form, index, time, live, dot);
      const { box, spot } = scene;
      const x = dot.x * cosYaw + dot.z * sinYaw;
      const depth = dot.z * cosYaw - dot.x * sinYaw;
      const y = dot.y * cosPitch - depth * sinPitch;
      const z = dot.y * sinPitch + depth * cosPitch;
      const near = 1 / (1 - 0.16 * z);
      const tx = spot.x + box.x + x * box.half * near;
      const ty = spot.y + box.y + y * box.half * box.lift * near;
      const tz = z * box.half;

      if (snap) {
        motion[at] = tx;
        motion[at + 1] = ty;
        motion[at + 2] = tz;
        motion[at + 3] = motion[at + 4] = motion[at + 5] = 0;
      } else {
        if (freed) {
          const dx = tx - motion[at];
          const dy = ty - motion[at + 1];
          const far = Math.hypot(dx, dy) || 1;
          const kick = Math.min(far, 260) * (0.3 + 0.4 * GRAIN[index]);
          motion[at + 3] += (-dy / far) * kick;
          motion[at + 4] += (dx / far) * kick;
        } else if (Math.hypot(tx - goal[index * 2], ty - goal[index * 2 + 1]) > box.half * JUMP) {
          motion[at] += tx - goal[index * 2];
          motion[at + 1] += ty - goal[index * 2 + 1];
        }
        if (stir && stir.strength > 0.01) {
          const dx = motion[at] - stir.x;
          const dy = motion[at + 1] - stir.y;
          const far = Math.hypot(dx, dy);
          if (far < REACH) {
            const fall = (1 - far / REACH) ** 2 * stir.strength;
            const away = far > 1 ? 1 / far : 0;
            motion[at + 3] += (dx * away * 3600 + stir.vx * 7) * fall * stroke;
            motion[at + 4] += (dy * away * 3600 + stir.vy * 7) * fall * stroke;
          }
        }
        const spring = SPRINGS[scene.form];
        const pull = spring.pull * (0.8 + 0.42 * GRAIN[index]);
        springStep(motion[at] - tx, motion[at + 3], pull, spring.damping, dt, out);
        motion[at] = tx + out.offset;
        motion[at + 3] = out.speed;
        springStep(motion[at + 1] - ty, motion[at + 4], pull, spring.damping, dt, out);
        motion[at + 1] = ty + out.offset;
        motion[at + 4] = out.speed;
        springStep(motion[at + 2] - tz, motion[at + 5], pull, spring.damping, dt, out);
        motion[at + 2] = tz + out.offset;
        motion[at + 5] = out.speed;
      }

      goal[index * 2] = tx;
      goal[index * 2 + 1] = ty;

      const { palette } = scene;
      const tone = Math.max(0, dot.tone);
      const low = tone > 3 ? Math.round(tone) : Math.floor(tone);
      const blend = tone > 3 ? 0 : tone - low;
      const from = palette[low];
      const to = palette[Math.min(low + 1, 3)];
      const foam = palette[3];
      const size = dot.size * box.grain * near;
      const bright = scene.glow * Math.min(1, Math.max(0, (tone - 1.2) / 1.8, dot.shine));
      for (let channel = 0; channel < 3; channel++) {
        const plain = blend ? from[channel] + (to[channel] - from[channel]) * blend : from[channel];
        const lit = plain + (foam[channel] - plain) * dot.shine;
        tint[at + channel] += (lit - tint[at + channel]) * ease;
      }
      tint[at + 3] += (dot.alpha - tint[at + 3]) * ease;
      tint[at + 4] += (size - tint[at + 4]) * ease;
      tint[at + 5] += (bright - tint[at + 5]) * ease;

      const px = motion[at];
      const py = motion[at + 1];
      const field = index * FIELDS;
      drawn[field] = px;
      drawn[field + 1] = py;
      drawn[field + 2] = Math.max(0, tint[at + 4]);
      drawn[field + 3] = tint[at];
      drawn[field + 4] = tint[at + 1];
      drawn[field + 5] = tint[at + 2];
      drawn[field + 6] = tint[at + 3];
      drawn[field + 7] = tint[at + 5];
      if (px < this.left) this.left = px;
      if (px > this.right) this.right = px;
      if (py < this.top) this.top = py;
      if (py > this.bottom) this.bottom = py;
    }
  }
}
