let held = false;
const listeners = new Set<() => void>();

export const isHeld = () => held;

export function setHeld(next: boolean): void {
  if (next === held) return;
  held = next;
  for (const listener of listeners) listener();
}

export function onHold(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}
