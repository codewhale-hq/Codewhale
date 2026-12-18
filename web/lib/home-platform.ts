export type HomePlatform = "macos" | "linux-x64" | "linux-arm64" | "windows" | "other";

export interface HomePlatformHints {
  platform?: string;
  mobile?: boolean;
  maxTouchPoints?: number;
  architecture?: string;
  bitness?: string;
}

const HANDHELD = /android|iphone|ipad|ipod|windows phone|mobile safari/i;
const CHROME_OS = /\bcros\b/i;
const LINUX_ARM64 = /aarch64|arm64|armv8/i;
const LINUX_OTHER_ARCH = /armv[67]|i[3-6]86|riscv|ppc|s390|mips|loongarch/i;

export function classifyHomePlatform(userAgent: string, hints: HomePlatformHints = {}): HomePlatform {
  const ua = userAgent.trim();
  const platform = hints.platform?.toLowerCase() ?? "";
  if (!ua) return "other";
  if (hints.mobile || HANDHELD.test(ua) || platform === "android" || platform === "ios") return "other";
  if (CHROME_OS.test(ua) || platform === "chrome os" || platform === "chromeos") return "other";
  if (/windows/i.test(ua) || platform === "windows") return "windows";
  if (/macintosh|mac os x/i.test(ua) || platform === "macos") {
    return (hints.maxTouchPoints ?? 0) > 1 ? "other" : "macos";
  }
  if (/linux|x11/i.test(ua) || platform === "linux") {
    if (!platform && (hints.maxTouchPoints ?? 0) > 1) return "other";
    const architecture = hints.architecture?.toLowerCase();
    if (architecture === "arm") return hints.bitness === "32" ? "other" : "linux-arm64";
    if (architecture === "x86") return hints.bitness === "32" ? "other" : "linux-x64";
    if (LINUX_ARM64.test(ua)) return "linux-arm64";
    if (LINUX_OTHER_ARCH.test(ua)) return "other";
    return "linux-x64";
  }
  return "other";
}
