"use client";

import { useEffect, useRef } from "react";
import { bringToLife } from "@/lib/living/life";

export function LivingWhale() {
  const canvas = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const surface = canvas.current;
    const root = surface?.parentElement;
    if (!surface || !root) return;
    let end = () => {};
    const begin = requestAnimationFrame(() => {
      end = bringToLife(root, surface);
    });
    return () => {
      cancelAnimationFrame(begin);
      end();
    };
  }, []);
  return <canvas ref={canvas} className="living-whale" aria-hidden="true" />;
}
