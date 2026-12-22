"use client";

import { useSyncExternalStore } from "react";
import { Icon } from "@/components/icon";
import { isHeld, onHold, setHeld } from "@/lib/living/hold";

export function HoldStill({ label }: { label: string }) {
  const held = useSyncExternalStore(onHold, isHeld, () => false);
  return (
    <button type="button" className="hold-still" aria-pressed={held} aria-label={label} title={label} onClick={() => setHeld(!held)}>
      <Icon name={held ? "play" : "pause"} className="icon" />
    </button>
  );
}
