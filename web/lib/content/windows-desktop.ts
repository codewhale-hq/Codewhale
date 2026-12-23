import type { WindowsDownload } from "../desktop-release";
import { fill, pickText } from "../i18n/dictionaries";

export const WINDOWS_DESKTOP_COPY = {
  name: "Windows · x64",
  download: { en: "Download for Windows", zh: "下载 Windows 版" },
  note: { en: "Version {version} for Windows 11 on x64.", zh: "{version} 版，适用于 x64 的 Windows 11。" },
  signed: { en: "Signed by {publisher}", zh: "由 {publisher} 签名" },
  limitsTitle: { en: "Before you install on Windows", zh: "在 Windows 上安装之前" },
  limits: [
    {
      en: "Windows has no command sandbox yet. A command you allow runs with your own access to files and the network. In Ask, Codewhale asks before shell commands that are not read-only.",
      zh: "Windows 目前没有命令沙箱。你允许的命令会以你自己的文件和网络权限运行。在 Ask 下，Codewhale 会在运行非只读的 shell 命令之前询问你。",
    },
    { en: "Computer Use on Windows is experimental.", zh: "Windows 上的 Computer Use 是实验性功能。" },
    {
      en: "Windows may show a SmartScreen warning because the app is new. Continue only if it names {publisher} as the publisher.",
      zh: "由于应用较新，Windows 可能会显示 SmartScreen 警告。仅当其中显示的发布者为 {publisher} 时才继续。",
    },
  ],
  release: { en: "Also available for Windows 11 on x64.", zh: "也提供适用于 x64 的 Windows 11 版本。" },
} as const;

export function windowsDesktopCopy(locale: string, download: WindowsDownload) {
  const text = (value: { en: string; zh: string }) => fill(pickText(value, locale), { version: download.version, publisher: download.publisher });
  return {
    name: WINDOWS_DESKTOP_COPY.name,
    download: text(WINDOWS_DESKTOP_COPY.download),
    note: text(WINDOWS_DESKTOP_COPY.note),
    signed: text(WINDOWS_DESKTOP_COPY.signed),
    limitsTitle: text(WINDOWS_DESKTOP_COPY.limitsTitle),
    limits: WINDOWS_DESKTOP_COPY.limits.map(text),
  };
}
