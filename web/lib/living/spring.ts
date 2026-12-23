export interface Spring {
  pull: number;
  damping: number;
}

export interface Motion {
  offset: number;
  speed: number;
}

export function springStep(offset: number, speed: number, pull: number, damping: number, dt: number, out: Motion): void {
  const decay = pull * damping;
  const swing = pull * Math.sqrt(1 - damping * damping);
  const fade = Math.exp(-decay * dt);
  const cos = Math.cos(swing * dt);
  const sin = Math.sin(swing * dt);
  const lead = (speed + decay * offset) / swing;
  out.offset = fade * (offset * cos + lead * sin);
  out.speed = fade * (speed * cos - (swing * offset + decay * lead) * sin);
}
