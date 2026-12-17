"use client";

import { useId, useRef, useState, type KeyboardEvent, type ReactNode } from "react";

export interface HeroSurfacePreviewProps {
  label: string;
  terminalLabel: string;
  desktopLabel: string;
  terminal: ReactNode;
  desktop: ReactNode;
  first?: SurfaceKey;
}

type SurfaceKey = "terminal" | "desktop";
const ORDER: Record<SurfaceKey, readonly SurfaceKey[]> = {
  terminal: ["terminal", "desktop"],
  desktop: ["desktop", "terminal"],
};

export function HeroSurfacePreview({
  label,
  terminalLabel,
  desktopLabel,
  terminal,
  desktop,
  first = "terminal",
}: HeroSurfacePreviewProps) {
  const surfaces = ORDER[first];
  const [active, setActive] = useState<SurfaceKey>(first);
  const tabs = useRef<(HTMLButtonElement | null)[]>([]);
  const id = useId();
  const labels: Record<SurfaceKey, string> = {
    terminal: terminalLabel,
    desktop: desktopLabel,
  };

  const move = (event: KeyboardEvent<HTMLDivElement>) => {
    const rtl = getComputedStyle(event.currentTarget).direction === "rtl";
    const current = surfaces.indexOf(active);
    const step: Record<string, number> = {
      ArrowRight: rtl ? -1 : 1,
      ArrowLeft: rtl ? 1 : -1,
      ArrowDown: 1,
      ArrowUp: -1,
    };
    let next: number;
    if (event.key === "Home") next = 0;
    else if (event.key === "End") next = surfaces.length - 1;
    else if (event.key in step) next = (current + step[event.key] + surfaces.length) % surfaces.length;
    else return;
    event.preventDefault();
    setActive(surfaces[next]);
    tabs.current[next]?.focus();
  };

  return (
    <div className="home-session" data-hero-surface-preview="">
      <div className="home-session-tabs" role="tablist" aria-label={label} onKeyDown={move}>
        {surfaces.map((surface, index) => (
          <button
            key={surface}
            ref={(node) => {
              tabs.current[index] = node;
            }}
            type="button"
            role="tab"
            id={`${id}-tab-${surface}`}
            aria-selected={active === surface}
            aria-controls={`${id}-panel-${surface}`}
            tabIndex={active === surface ? 0 : -1}
            onClick={() => setActive(surface)}
          >
            {labels[surface]}
          </button>
        ))}
      </div>
      <div
        role="tabpanel"
        id={`${id}-panel-${active}`}
        aria-labelledby={`${id}-tab-${active}`}
      >
        {active === "terminal" ? terminal : desktop}
      </div>
    </div>
  );
}
