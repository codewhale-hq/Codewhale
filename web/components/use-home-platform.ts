"use client";

import { useSyncExternalStore } from "react";
import { classifyHomePlatform, type HomePlatform, type HomePlatformHints } from "@/lib/home-platform";

interface UserAgentData {
  platform?: string;
  mobile?: boolean;
  getHighEntropyValues?: (hints: string[]) => Promise<{ architecture?: string; bitness?: string }>;
}

const listeners = new Set<() => void>();
let architecture: Pick<HomePlatformHints, "architecture" | "bitness"> = {};
let architectureRequested = false;
let architectureSettled = false;

function userAgentData(): UserAgentData | undefined {
  return (navigator as Navigator & { userAgentData?: UserAgentData }).userAgentData;
}

function subscribe(notify: () => void) {
  listeners.add(notify);
  const data = userAgentData();
  if (!architectureRequested && data?.getHighEntropyValues) {
    architectureRequested = true;
    data
      .getHighEntropyValues(["architecture", "bitness"])
      .then((values) => {
        architecture = { architecture: values.architecture, bitness: values.bitness };
      })
      .catch(() => {})
      .finally(() => {
        architectureSettled = true;
        listeners.forEach((listener) => listener());
      });
  }
  return () => {
    listeners.delete(notify);
  };
}

function readPlatform(): HomePlatform | null {
  const data = userAgentData();
  const platform = classifyHomePlatform(navigator.userAgent, {
    platform: data?.platform,
    mobile: data?.mobile,
    maxTouchPoints: navigator.maxTouchPoints,
    ...architecture,
  });
  if (platform === "linux-x64" && data?.getHighEntropyValues && !architectureSettled) return null;
  return platform;
}

const serverPlatform = () => null;

export function useHomePlatform(): HomePlatform | null {
  return useSyncExternalStore(subscribe, readPlatform, serverPlatform);
}
