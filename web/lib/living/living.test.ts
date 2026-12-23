import { execFileSync } from "node:child_process";
import { describe, expect, it } from "vitest";
import { FACTS } from "../facts.generated";
import { Body, type Scene } from "./body";
import { GUIDE, personAt, place, SPRINGS, STEPS, type Dot, type Form } from "./forms";
import { BODY, BODY_PITCH, CROWD, CROWD_PITCH, DOTS, POD, POD_PITCH } from "./lattice";
import { springStep } from "./spring";

const FORMS: Form[] = ["surface", "people", ...STEPS, ...GUIDE];
const blank = (): Dot => ({ x: 0, y: 0, z: 0, size: 0, tone: 0, alpha: 0, shine: 0 });

describe("the dotted whale", () => {
  it("keeps every dot of every shape finite, visible in size and near its stage", () => {
    expect(DOTS).toBe(1000);
    expect(Object.keys(SPRINGS).sort()).toEqual([...FORMS].sort());
    const dot = blank();
    for (const form of FORMS) {
      for (const time of [0, 0.7, 3.1, 12.4, 61.3]) {
        for (const live of [0, 1]) {
          for (let index = 0; index < DOTS; index++) {
            Object.assign(dot, blank());
            place(form, index, time, live, dot);
            const where = `${form} dot ${index} at ${time}`;
            if (!Object.values(dot).every(Number.isFinite)) throw new Error(`${where} is not finite`);
            if (Math.abs(dot.x) > 1.3 || Math.abs(dot.y) > 1.3) throw new Error(`${where} leaves the stage`);
            if (dot.size < 0 || (dot.size === 0 && dot.alpha > 0.05) || dot.size > 0.06) throw new Error(`${where} has size ${dot.size}`);
            if (dot.alpha < 0 || dot.alpha > 1.2) throw new Error(`${where} has alpha ${dot.alpha}`);
          }
        }
      }
    }
  });

  it("gives each contributor exactly one dot", () => {
    expect(CROWD).toHaveLength(FACTS.contributorCount);
    const people = Array.from({ length: DOTS }, (_, index) => personAt(index)).filter((person) => person >= 0);
    expect(people).toEqual(CROWD.map((_, person) => person));
  });

  it("draws the eye of every whale as one missing dot", () => {
    const eye = { x: 294.2 / 256 - 1, y: 337.2 / 256 - 1 };
    for (const [dots, pitch] of [[BODY, BODY_PITCH], [POD, POD_PITCH], [CROWD, CROWD_PITCH]] as const) {
      const away = dots.map(({ x, y }) => Math.hypot(x - eye.x, y - eye.y) / pitch);
      expect(Math.min(...away)).toBeGreaterThan(0.72);
      expect(away.filter((distance) => distance < 1.7)).toHaveLength(8);
    }
  });

  it("moves the same distance at 30, 60 and 120 frames a second", () => {
    for (const { pull, damping } of Object.values(SPRINGS)) {
      const ends = [30, 60, 120].map((rate) => {
        const motion = { offset: 1, speed: 0 };
        for (let frame = 0; frame < rate / 2; frame++) springStep(motion.offset, motion.speed, pull, damping, 1 / rate, motion);
        return motion;
      });
      for (const end of ends) {
        expect(end.offset).toBeCloseTo(ends[0].offset, 9);
        expect(end.speed).toBeCloseTo(ends[0].speed, 9);
      }
    }
  });

  it("moves with the block it belongs to and settles there after a long jump", () => {
    const scene = (x: number, y: number): Scene => ({
      form: "undo",
      spot: { x, y, dx: 0, dy: 0 },
      box: { x: 0, y: 0, half: 200, lift: 1, grain: 200 },
      palette: Array.from({ length: 7 }, () => [0, 0, 1] as const),
      glow: 0,
    });
    const from = scene(300, 400);
    const body = new Body(from);
    body.snap(from, 0, 0);
    const middle = () => (body.top + body.bottom) / 2;
    const start = middle();
    Object.assign(from.spot, { y: 900, dy: 500 });
    body.carry();
    expect(middle()).toBeCloseTo(start + 500, 2);
    body.advance(0.016, 0, 0.016, 0, { yaw: 0, pitch: 0 }, null);
    expect(middle()).toBeCloseTo(start + 500, 0);

    body.go([{ scene: scene(300, 4400), after: 0 }], 1);
    for (let frame = 0; frame < 210; frame++) body.advance(1 + frame / 60, 0, 1 / 60, 0, { yaw: 0, pitch: 0 }, null);
    expect(Math.abs(middle() - (start + 4000))).toBeLessThan(2);
  });

  it("is generated from the brand mark and the contributor record", () => {
    for (const script of ["build-dot-whale", "build-contributor-whale"]) {
      expect(() => execFileSync(process.execPath, [`scripts/${script}.mjs`, "--check"], { stdio: "pipe" }), script).not.toThrow();
    }
  });
});
