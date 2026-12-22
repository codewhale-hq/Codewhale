import RELEASED from "@/data/desktop-media.json";
import NEXT from "@/data/desktop-media-0.10.6.json";
import { appWhaleVersion } from "./app-whale";

export type DesktopShotId = (typeof RELEASED.shots)[number]["id"] | (typeof NEXT.shots)[number]["id"] | "working" | "working-close";

type Shot = { id: string; source: string; crop?: { left: number; top: number; width: number; height: number } };
type Output = { width: number; height: number; bytes: number; sha256: string };
export type DesktopMedia = { outDir: string; widths: number[]; shots: Shot[]; outputs: Record<string, Output> };

export const RELEASED_MEDIA: DesktopMedia = RELEASED;
export const NEXT_MEDIA: DesktopMedia = NEXT;

const has = (media: DesktopMedia, id: DesktopShotId) => media.shots.some((shot) => shot.id === id);

export function desktopMedia(version: string | null = appWhaleVersion()): DesktopMedia {
  return version ? NEXT_MEDIA : RELEASED_MEDIA;
}

export function capturedVersion(media: DesktopMedia = desktopMedia()): string | null {
  return media === NEXT_MEDIA ? NEXT.capture.version : null;
}

export function hasDesktopShot(id: DesktopShotId, media: DesktopMedia = desktopMedia()): boolean {
  return has(media, id);
}

export function mediaForShot(id: DesktopShotId, media: DesktopMedia = desktopMedia()): DesktopMedia {
  return has(media, id) ? media : RELEASED_MEDIA;
}
