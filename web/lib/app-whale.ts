import { DESKTOP_RELEASE, type DesktopReleaseFact } from "./desktop-release";
import { compareVersions } from "./features";
import type { HomeDict } from "./i18n/dictionaries/types";
import { LAUNCH_PREVIEW } from "./launch-preview";
import type { StepForm } from "./living/forms";

export const APP_WHALE_SINCE = "0.10.6";

export function appWhaleVersion(release: DesktopReleaseFact | null = DESKTOP_RELEASE, preview: boolean = LAUNCH_PREVIEW): string | null {
  const order = release ? compareVersions(release.version, APP_WHALE_SINCE) : null;
  if (release && order !== null && order >= 0) return release.version;
  return preview ? APP_WHALE_SINCE : null;
}

export function whaleStepsText(home: HomeDict): { label: string; hold: string; steps: Record<StepForm, string> } {
  return {
    label: home.whaleStepsLabel,
    hold: home.holdStill,
    steps: {
      whale: home.whaleStepRest,
      reading: home.whaleStepRead,
      searching: home.whaleStepSearch,
      editing: home.whaleStepEdit,
      running: home.whaleStepRun,
      delegating: home.whaleStepAgents,
    },
  };
}
