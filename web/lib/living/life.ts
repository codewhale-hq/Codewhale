import { Body, GATHERED, type Box, type Look, type Move, type Palette, type Scene, type Spot, type Stir } from "./body";
import type { Form } from "./forms";
import { isHeld, onHold } from "./hold";
import { Stage } from "./stage";

export const ARRIVE = "living:arrive";
export const LEAVE = "living:leave";

const INKS = ["deep", "mid", "light", "foam", "mint", "lilac", "rose"] as const;
const MARGIN = 220;
const REST_FRAME = 30;
const RESTLESS = 30;
const RISE = 3;
const HUSH = 2;
const WATERLINE = 0.54;
const BREADTH = 1.5;
const GUTTER = 16;
const CREST = 0.1;
const LINE_GRAIN = 260;
const STILL_AT = 2.2;
const CENTRING = 0.6;
const LINE_WEIGHT = 0.6;
const IN_VIEW = 0.4;
const FLAT: ReadonlySet<Form> = new Set<Form>(["surface", "undo", "people"]);

interface Perch {
  element: HTMLElement;
  home: Form;
  spot: Spot;
  breach: boolean;
}

const clamp = (value: number, low: number, high: number) => Math.min(high, Math.max(low, value));

function ink(value: string): readonly [number, number, number] {
  const hex = value.trim().replace("#", "");
  const at = (from: number) => Number.parseInt(hex.slice(from, from + 2), 16) / 255;
  return hex.length === 6 ? [at(0), at(2), at(4)] : [0.2, 0.45, 0.85];
}

function arrive({ element }: Perch): void {
  element.dataset.met = "";
  element.dispatchEvent(new CustomEvent(ARRIVE));
}

const leave = ({ element }: Perch) => element.dispatchEvent(new CustomEvent(LEAVE));

function findPerches(root: HTMLElement): Perch[] {
  return Array.from(root.querySelectorAll<HTMLElement>("[data-perch]"), (element) => ({
    element,
    home: element.dataset.perch as Form,
    spot: { x: 0, y: 0, dx: 0, dy: 0 },
    breach: element.hasAttribute("data-perch-breach"),
  }));
}

export function bringToLife(root: HTMLElement, canvas: HTMLCanvasElement): () => void {
  const stage = Stage.on(canvas);
  if (!stage) {
    root.dataset.livingOff = "";
    return () => {};
  }

  const reduced = window.matchMedia("(prefers-reduced-motion: reduce)");
  const perches = findPerches(root);
  const ending = new AbortController();
  const { signal } = ending;
  const look: Look = { yaw: 0, pitch: 0 };
  const stir: Stir = { x: 0, y: 0, vx: 0, vy: 0, strength: 0 };
  let pointer: { x: number; y: number; at: number } | null = null;
  let body: Body | null = null;
  let active: Perch | null = null;
  let greeted: Perch | null = null;
  let request = 0;
  let last = 0;
  let clock = 0;
  let live = 1;
  let canvasTop = 0;
  let canvasHeight = 0;
  let tallest = 0;
  let viewTop = 0;
  let stirred = 0;
  let scrolled = 0;
  let opening = 0;
  let glowing = false;

  const now = () => performance.now() / 1000;
  const still = () => reduced.matches || isHeld();
  const formOf = (perch: Perch) => (perch.element.dataset.form as Form | undefined) ?? perch.home;

  const locate = () => {
    const origin = root.getBoundingClientRect();
    for (const { element, spot } of perches) {
      const rect = element.getBoundingClientRect();
      if (rect.width === 0) continue;
      const x = rect.left - origin.left + rect.width / 2;
      const y = rect.top - origin.top + rect.height / 2;
      spot.dx = x - spot.x;
      spot.dy = y - spot.y;
      spot.x = x;
      spot.y = y;
    }
    body?.carry();
  };

  const boxOf = (perch: Perch, form: Form): Box => {
    const rect = perch.element.getBoundingClientRect();
    if (form === "surface") {
      const half = rect.width / 2;
      return { x: 0, y: 0, half, lift: Math.min(1, rect.height / 2 / (half * CREST)), grain: Math.min(half, LINE_GRAIN) };
    }
    const half = Math.min(rect.width, rect.height) / 2;
    return { x: 0, y: 0, half, lift: 1, grain: half };
  };

  const sceneOf = (perch: Perch, form = formOf(perch)): Scene => {
    const style = getComputedStyle(perch.element);
    const palette: Palette = INKS.map((name) => ink(style.getPropertyValue(`--living-${name}`)));
    return { form, spot: perch.spot, box: boxOf(perch, form), palette, glow: Number(style.getPropertyValue("--living-glow")) || 0 };
  };

  const lineOf = (scene: Scene): Scene => {
    const { box, spot } = scene;
    const room = Math.min(spot.x, root.clientWidth - spot.x) - GUTTER;
    return { ...scene, form: "surface", box: { ...box, y: box.half * WATERLINE, half: Math.min(box.half * BREADTH, room) } };
  };

  const seen = (perch: Perch) => {
    const rect = perch.element.getBoundingClientRect();
    if (rect.width === 0 || rect.height === 0) return 0;
    const overlap = Math.min(rect.bottom, window.innerHeight) - Math.max(rect.top, 0);
    return Math.max(0, overlap) / Math.min(rect.height, window.innerHeight);
  };

  const pull = (perch: Perch, share: number) => {
    const rect = perch.element.getBoundingClientRect();
    const away = Math.abs((rect.top + rect.bottom) / 2 / window.innerHeight - 0.5);
    return share * (perch.home === "surface" ? LINE_WEIGHT : 1) - CENTRING * away;
  };

  const place = () => {
    const height = root.offsetHeight;
    tallest = Math.max(tallest, window.innerHeight);
    canvasHeight = Math.min(tallest + MARGIN * 2, height);
    stage.resize(root.clientWidth, canvasHeight, Math.min(window.devicePixelRatio || 1, 2));
    viewTop = -root.getBoundingClientRect().top;
    const wanted = clamp(viewTop - MARGIN, 0, Math.max(0, height - canvasHeight));
    if (Math.abs(wanted - canvasTop) > MARGIN / 2 || canvasTop + canvasHeight > height || canvas.style.transform === "") {
      canvasTop = Math.round(wanted);
      canvas.style.transform = `translateY(${canvasTop}px)`;
    }
  };

  const wake = () => {
    if (request === 0 && !document.hidden) request = requestAnimationFrame(frame);
  };

  const travel = (perch: Perch, moves: (scene: Scene) => Move[], since = now()) => {
    const scene = sceneOf(perch);
    glowing = scene.glow > 0;
    if (body) body.go(moves(scene), since);
    wake();
  };

  const greet = (perch: Perch) => {
    if (perch === greeted || seen(perch) <= IN_VIEW) return;
    greeted = perch;
    arrive(perch);
  };

  const settleOn = (perch: Perch) => {
    if (perch === active) return;
    if (active) leave(active);
    greeted = null;
    active = perch;
    window.clearTimeout(opening);
    place();
    locate();
    let since = now();
    if (body) {
      const above = viewTop - 140 - body.bottom;
      const below = viewTop + window.innerHeight + 140 - body.top;
      const gap = above > 0 ? above : Math.min(0, below);
      if (gap !== 0) {
        body.shift(0, gap);
        since -= GATHERED;
      }
    }
    travel(perch, (scene) => [{ scene, after: 0 }], since);
    greet(perch);
  };

  const rank = () =>
    perches
      .filter((perch) => perch.element.offsetWidth > 0)
      .map((perch) => ({ perch, share: seen(perch) }))
      .map((entry) => ({ ...entry, pull: pull(entry.perch, entry.share) }))
      .sort((left, right) => right.pull - left.pull);

  const choose = () => {
    if (still() || !body) return;
    const ranked = rank();
    const best = ranked[0];
    const current = ranked.find((entry) => entry.perch === active);
    for (const { perch, share } of ranked) if (share > 0.9) perch.element.dataset.met = "";
    if (best && best.share > IN_VIEW && (!current || best.pull > current.pull + 0.12)) settleOn(best.perch);
    if (active) greet(active);
  };

  const drawStill = () => {
    place();
    locate();
    const best = rank()[0];
    if (!best || best.share === 0) {
      stage.clear();
      return;
    }
    const scene = sceneOf(best.perch);
    const pose = new Body(scene);
    pose.snap(scene, STILL_AT, scene.form === "whale" ? 0 : 1);
    stage.draw(pose.drawn, canvasTop, scene.glow > 0);
  };

  function frame(ms: number) {
    request = 0;
    if (signal.aborted || document.hidden || still() || !body) return;
    const at = ms / 1000;
    const busy = !body.settled(now()) || stir.strength > 0.03 || at - scrolled < 0.7;
    if (!busy && ms - last < REST_FRAME) {
      request = requestAnimationFrame(frame);
      return;
    }
    const dt = clamp((ms - last) / 1000, 0.001, 0.25);
    last = ms;

    const before = viewTop;
    place();
    const drift = viewTop - before;
    locate();
    if (Math.abs(drift) > 0.5 && Math.abs(drift) < window.innerHeight) body.push(clamp(drift * 0.4, -30, 30));

    const free = active && !FLAT.has(formOf(active)) && pointer && at - pointer.at < 6;
    const spot = free && active ? active.spot : null;
    const goalYaw = spot && pointer ? clamp((pointer.x - spot.x) / (window.innerWidth * 0.5), -1, 1) * 0.42 : 0;
    const goalPitch = spot && pointer ? -clamp((pointer.y - spot.y) / (window.innerHeight * 0.5), -1, 1) * 0.26 : 0;
    const follow = 1 - Math.exp(-dt * 3.2);
    look.yaw += (goalYaw - look.yaw) * follow;
    look.pitch += (goalPitch - look.pitch) * follow;

    const goalLive = at - stirred < RESTLESS ? 1 : 0;
    live += (goalLive - live) * (1 - Math.exp(-dt * 1.2));
    clock += dt * (0.25 + 0.75 * live);
    body.advance(now(), clock, dt, live, look, stir);
    stir.strength *= Math.exp(-dt * 6);

    stage!.draw(body.drawn, canvasTop, glowing);

    const inView = body.bottom > viewTop - 40 && body.top < viewTop + window.innerHeight + 40;
    const awaited = !inView && active !== null && seen(active) > 0;
    if (busy || ((inView || awaited) && live > 0.02)) request = requestAnimationFrame(frame);
  }

  const start = () => {
    cancelAnimationFrame(request);
    request = 0;
    window.clearTimeout(opening);
    greeted = null;
    if (still()) {
      if (active) leave(active);
      active = null;
      body = null;
      root.dataset.living = "still";
      drawStill();
      return;
    }
    place();
    locate();
    const first = rank()[0]?.perch;
    if (!first) return;
    const scene = sceneOf(first);
    body = new Body(scene);
    body.snap(scene, 0, 0);
    glowing = scene.glow > 0;
    active = first;
    live = 0;
    last = performance.now();
    stirred = now();
    stage.draw(body.drawn, canvasTop, glowing);
    root.dataset.living = "on";
    if (first.breach && viewTop < window.innerHeight / 3) {
      opening = window.setTimeout(() => {
        if (active === first) travel(first, (whale) => [{ scene: lineOf(whale), after: 0 }, { scene: whale, after: RISE }]);
      }, HUSH * 1000);
    }
    greet(first);
    wake();
  };

  const refresh = () => {
    if (still()) drawStill();
    else if (!body || !active || active.element.offsetWidth === 0) start();
    else {
      const scene = sceneOf(active);
      glowing = scene.glow > 0;
      body.go([{ scene, after: 0 }], now() - 1);
      choose();
      wake();
    }
  };

  const listen = { signal, passive: true } as const;
  window.addEventListener("scroll", () => {
    if (still()) {
      if (request === 0) request = requestAnimationFrame(() => {
        request = 0;
        if (still()) drawStill();
      });
      return;
    }
    scrolled = stirred = now();
    choose();
    wake();
  }, listen);
  window.addEventListener("pointermove", (event) => {
    if (event.pointerType === "touch" || still()) return;
    const origin = root.getBoundingClientRect();
    const x = event.clientX - origin.left;
    const y = event.clientY - origin.top;
    const at = now();
    if (pointer && at - pointer.at < 0.12) {
      const gap = Math.max(at - pointer.at, 0.004);
      stir.vx = clamp((x - pointer.x) / gap, -1400, 1400);
      stir.vy = clamp((y - pointer.y) / gap, -1400, 1400);
      stir.strength = Math.min(1, stir.strength + Math.hypot(x - pointer.x, y - pointer.y) / 90);
    }
    stir.x = x;
    stir.y = y;
    pointer = { x, y, at };
    stirred = at;
    wake();
  }, listen);
  document.addEventListener("visibilitychange", () => {
    last = performance.now();
    wake();
  }, listen);
  reduced.addEventListener("change", start, { signal });
  canvas.addEventListener("webglcontextlost", () => {
    root.dataset.livingOff = "";
    ending.abort();
  }, { signal });
  signal.addEventListener("abort", onHold(start), { once: true });

  const shapes = new MutationObserver((changes) => {
    const changed = changes.some((change) => change.target === active?.element);
    if (still()) drawStill();
    else if (changed && active) {
      stirred = now();
      travel(active, (scene) => [{ scene, after: 0 }]);
    }
  });
  shapes.observe(root, { subtree: true, attributes: true, attributeFilter: ["data-form"] });
  const theme = new MutationObserver(refresh);
  theme.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
  const size = new ResizeObserver(refresh);
  size.observe(root);

  signal.addEventListener("abort", () => {
    for (const watcher of [shapes, theme, size]) watcher.disconnect();
    cancelAnimationFrame(request);
    window.clearTimeout(opening);
    delete root.dataset.living;
  }, { once: true });

  start();
  return () => ending.abort();
}
