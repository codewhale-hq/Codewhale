/**
 * availability.ts — where Codewhale runs today, one row per surface.
 *
 * /product and /app both render these rows. A row lists the pages that show
 * it; wording changes here change every page at once.
 */

import { DESKTOP_RELEASE, desktopDownloads, linuxDownloads, type DesktopDownload, type DesktopReleaseFact, type LinuxDownloads } from "../desktop-release";
import { stateLabel, STATE_TONE, surfaceCapabilities, surfaceState, type SurfaceId, type SurfaceState, type SurfaceTone } from "../surface-states";
import { pickText } from "../i18n/dictionaries";
import type { LocalizedText } from "./vocabulary";

export type AvailabilityTone = SurfaceTone;

export interface ProductAvailabilityRow {
  id: Extract<SurfaceId, "terminal" | "local-browser" | "vscode" | "hosted-web" | "desktop" | "phone" | "computer-use">;
  surface: LocalizedText;
  pages: ReadonlyArray<"product" | "app">;
  detail: LocalizedText;
  detailReleased?: LocalizedText;
  detailReleasedLinux?: LocalizedText;
  releaseNote?: LocalizedText;
  /** Locale-relative route with the full story, an absolute external URL, or null. */
  href: string | null;
  linkLabel: LocalizedText | null;
}

export const AVAILABILITY_ROWS: ProductAvailabilityRow[] = [
  {
    id: "terminal",
    surface: { en: "Terminal", zh: "终端" },
    pages: ["product", "app"],
    detail: {
      en: "Install release binaries for Linux, macOS, or Windows; npm and Cargo also work, and Android on Termux is a preview. The interactive TUI and codewhale exec for scripts ship together.",
      zh: "安装适用于 Linux、macOS 或 Windows 的发布版二进制；也可以用 npm 和 Cargo 安装，Android 上的 Termux 为预览。交互式 TUI 与用于脚本的 codewhale exec 一同发布。",
    },
    href: "/install",
    linkLabel: { en: "Install guide", zh: "安装指南" },
  },
  {
    id: "local-browser",
    surface: { en: "Local browser", zh: "本地浏览器" },
    pages: ["product", "app"],
    detail: {
      en: "Run codewhale web to open Codewhale in your browser. Read the conversation, send a task, and answer approvals on your machine. It comes with the terminal and needs no account.",
      zh: "运行 codewhale web，在浏览器中打开 Codewhale。在本机上查看对话、发送任务并回应审批。它随终端提供，无需账号。",
    },
    href: "/docs/web",
    linkLabel: { en: "Local browser guide", zh: "本地浏览器指南" },
  },
  {
    id: "vscode",
    surface: { en: "CodeWhale GUI (VS Code)", zh: "CodeWhale GUI（VS Code）" },
    pages: ["product"],
    detail: {
      en: "A separate community project: chat, threads, and file changes in a VS Code sidebar over the local Runtime. Install it from the VS Code Marketplace; the source is on GitHub.",
      zh: "独立的社区项目：在 VS Code 侧边栏中连接本地 Runtime，进行对话、管理线程并查看文件变更。可从 VS Code Marketplace 安装；源码见 GitHub。",
    },
    href: "https://marketplace.visualstudio.com/items?itemName=HengQuWorld.brotherwhale-vscode",
    linkLabel: { en: "VS Code Marketplace", zh: "VS Code Marketplace" },
  },
  {
    id: "hosted-web",
    surface: { en: "Browser app", zh: "浏览器应用" },
    pages: ["product", "app"],
    detail: {
      en: "Being rebuilt to match the desktop app, and not open yet. For a browser view today, run codewhale web on your machine.",
      zh: "正在重建，以与桌面应用保持一致，暂未开放。如需现在在浏览器中使用，请在本机运行 codewhale web。",
    },
    href: null,
    linkLabel: null,
  },
  {
    id: "desktop",
    surface: { en: "Desktop", zh: "桌面端" },
    pages: ["product", "app"],
    detail: {
      en: "A desktop app on the same engine. Run several sessions side by side, set what each may do from the Permissions menu, and review and commit changes in the side panel. No public download yet.",
      zh: "基于同一引擎的桌面应用。可以并排运行多个会话，在 Permissions 菜单中设定每个会话无需询问即可做什么，并在侧边面板中审阅和提交修改。暂无公开下载。",
    },
    detailReleased: {
      en: "A desktop app on the same engine. Run several sessions side by side, set what each may do from the Permissions menu, and review and commit changes in the side panel.",
      zh: "基于同一引擎的桌面应用。可以并排运行多个会话，在 Permissions 菜单中设定每个会话无需询问即可做什么，并在侧边面板中审阅和提交修改。",
    },
    detailReleasedLinux: {
      en: "A desktop app on the same engine, for macOS and Linux. Run several sessions side by side, set what each may do from the Permissions menu, and review and commit changes in the side panel.",
      zh: "基于同一引擎的桌面应用，提供 macOS 和 Linux 版。可以并排运行多个会话，在 Permissions 菜单中设定每个会话无需询问即可做什么，并在侧边面板中审阅和提交修改。",
    },
    releaseNote: {
      en: "Windows x64: the 0.10.5 installer passed installation and update tests. The public download is pending code signing.",
      zh: "Windows x64：0.10.5 版安装程序已通过安装和更新测试，完成代码签名后将开放下载。",
    },
    href: null,
    linkLabel: null,
  },
  {
    id: "phone",
    surface: { en: "Phone", zh: "手机" },
    pages: ["app"],
    detail: {
      en: "The phone app is not available to the public yet.",
      zh: "手机应用尚未向公众开放。",
    },
    href: null,
    linkLabel: null,
  },
  {
    id: "computer-use",
    surface: { en: "Computer Use (Mac & Windows)", zh: "Computer Use（Mac 与 Windows）" },
    pages: ["product"],
    detail: { en: "Native desktop control for macOS 13.5+ (notarized app with ScreenCaptureKit sharing, virtual display parking, and live MCP App viewport) and Windows 11 x64 preview (PrintWindow background capture, UIA accessibility, and live viewport). Bundled in Codewhale Desktop or installable as a standalone helper.", zh: "适用于 macOS 13.5+（经过公证的应用，支持 ScreenCaptureKit 按窗口共享、虚拟显示器停靠和实时 MCP App 视口）和 Windows 11 x64 预览版（PrintWindow 后台采集、UIA 无障碍和实时视口）的原生桌面控制。已内置于 Codewhale 桌面应用，也可作为独立助手安装。" },
    href: "/computer-use",
    linkLabel: { en: "Set up Computer Use", zh: "设置 Computer Use" },
  },
];

export interface AvailabilityView {
  state: SurfaceState;
  status: string;
  tone: SurfaceTone;
  detail: string;
  link: boolean;
  downloads: DesktopDownload[];
  linux: LinuxDownloads | null;
}

export function describeRow(
  row: ProductAvailabilityRow,
  locale: string,
  desktopRelease: DesktopReleaseFact | null = DESKTOP_RELEASE,
): AvailabilityView {
  const context = { desktopRelease };
  const state = surfaceState(row.id, context);
  const capabilities = surfaceCapabilities(row.id, context);
  const linux = capabilities.download ? linuxDownloads(desktopRelease) : null;
  const released = linux && row.detailReleasedLinux ? row.detailReleasedLinux : row.detailReleased;
  const detail = pickText(capabilities.download && released ? released : row.detail, locale);
  return {
    state,
    status: stateLabel(state, locale),
    tone: STATE_TONE[state],
    detail: row.releaseNote ? `${detail} ${pickText(row.releaseNote, locale)}` : detail,
    link: capabilities.link && row.href !== null && row.linkLabel !== null,
    downloads: capabilities.download ? desktopDownloads(desktopRelease) : [],
    linux,
  };
}
