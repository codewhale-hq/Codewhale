/**
 * app-page.ts — the copy for /app, the page about the desktop app.
 *
 * TRUTH CONTRACT: the desktop app is released, and its platforms and downloads
 * are rendered from data/desktop-published-release.json, never typed here. The
 * terminal and the local browser client (codewhale web) are released. Captures
 * come from lib/desktop-media.ts, and a feature without a capture in the
 * current set is left out. Nothing here names prices, plans, hours, dates or an
 * auth vendor, and the page never links to the hosted app.
 */

import { capturedVersion, desktopMedia, hasDesktopShot, type DesktopMedia, type DesktopShotId } from "../desktop-media";
import { DESKTOP_RELEASE, desktopDownloads, linuxDownloads, windowsDownload, type DesktopReleaseFact } from "../desktop-release";
import { fill, pickText } from "../i18n/dictionaries";
import { surfaceCapabilities } from "../surface-states";
import { PLUGINS_COPY } from "./plugins";
import type { LocalizedText } from "./vocabulary";

export interface AppShot {
  file: DesktopShotId;
  narrow?: DesktopShotId;
  alt: LocalizedText;
}

export interface AppFeature {
  id: string;
  wide?: true;
  title: LocalizedText;
  body: LocalizedText;
  shot: AppShot;
  link?: { href: string; label: LocalizedText };
}

export interface AppRow {
  title: LocalizedText;
  body: LocalizedText;
}

export const APP_COPY = {
  metadata: {
    title: { en: "Desktop app · Codewhale", zh: "桌面应用 · Codewhale" },
    description: {
      en: "The Codewhale desktop app for macOS runs several sessions at once and works with the model you already have.",
      zh: "Codewhale macOS 桌面应用可以同时运行多个会话，并使用你已有的模型。",
    },
  },
  metadataWithWindows: {
    description: {
      en: "The Codewhale desktop app for macOS, Windows and Linux runs several sessions at once and works with the model you already have.",
      zh: "Codewhale macOS、Windows 和 Linux 桌面应用可以同时运行多个会话，并使用你已有的模型。",
    },
  },
  metadataWithLinux: {
    description: {
      en: "The Codewhale desktop app for macOS and Linux runs several sessions at once and works with the model you already have.",
      zh: "Codewhale macOS 和 Linux 桌面应用可以同时运行多个会话，并使用你已有的模型。",
    },
  },
  title: {
    en: "Work on several things at once",
    zh: "同时处理多件事",
  },
  lede: {
    en: "Give each task its own session and switch between them.",
    zh: "为每项任务单独开一个会话，并在会话之间切换。",
  },
  titleNoDownload: {
    en: "The desktop app runs the same agent as the terminal",
    zh: "桌面应用与终端运行同一个智能体",
  },
  ledeNoDownload: {
    en: "You can install the terminal app today and use the same agent.",
    zh: "你现在就可以安装终端应用，使用同一个智能体。",
  },
  notes: {
    mac: { en: "Version {version} for macOS 13 or later.", zh: "{version} 版，适用于 macOS 13 或更高版本。" },
    linux: { en: "Version {version} for Linux x64.", zh: "{version} 版，适用于 Linux x64。" },
    other: { en: "For macOS 13 or later.", zh: "适用于 macOS 13 或更高版本。" },
    otherWithLinux: { en: "For macOS 13 or later and Linux x64.", zh: "适用于 macOS 13 或更高版本和 Linux x64。" },
    otherWithWindows: { en: "For macOS 13 or later, Windows 11 on x64 and Linux x64.", zh: "适用于 macOS 13 或更高版本、x64 的 Windows 11 和 Linux x64。" },
  },
  surfaces: {
    desktop: { en: "Desktop", zh: "桌面端" },
    browser: { en: "Browser app", zh: "浏览器应用" },
  },
  actions: {
    install: { en: "Install the terminal app", zh: "安装终端应用" },
    guide: { en: "Use codewhale web", zh: "使用 codewhale web" },
    signIn: { en: "How sign-in works", zh: "登录方式" },
    downloads: { en: "See the downloads", zh: "查看下载" },
    allDownloads: { en: "All downloads and checksums", zh: "全部下载与校验和" },
  },
  guidePath: "/docs/web",

  shotsScope: {
    en: "These screens come from the released 0.10.5 desktop app for macOS, with step-5 from StepFun.",
    zh: "以下画面来自已发布的 macOS 版 0.10.5 桌面应用，使用 StepFun 的 step-5。",
  },
  shotsScopeNext: {
    en: "These screens come from version {version} for macOS.",
    zh: "以下画面来自 macOS 版 {version}。",
  },
  heroShot: {
    file: "review",
    narrow: "review-panel",
    alt: {
      en: "The desktop app with its review panel open. It lists the changed files and shows the lines added and removed, with Stage, Discard and Viewed controls.",
      zh: "打开审阅面板的桌面应用：列出有改动的文件，显示新增和删除的行，并提供 Stage、Discard 和 Viewed 控件。",
    },
  } satisfies AppShot,
  heroCaption: {
    en: "The review panel with a change ready to check.",
    zh: "审阅面板中有一处等待检查的修改。",
  },
  features: [
    {
      id: "sessions",
      title: { en: "Run more than one session in a folder", zh: "在同一个文件夹中运行多个会话" },
      body: {
        en: "Sessions waiting for you are at the top of the list, above the ones that are ready or idle.",
        zh: "等你处理的会话排在列表最上方，已就绪和空闲的会话排在下面。",
      },
      shot: {
        file: "session-list",
        alt: {
          en: "The session list of the desktop app with five sessions in one folder: two waiting for you at the top, two under Ready and one under Idle.",
          zh: "桌面应用的会话列表：同一个文件夹下有五个会话，最上方两个在等你处理，两个在 Ready 下，一个在 Idle 下。",
        },
      },
    },
    {
      id: "plugins",
      wide: true,
      title: { en: "Add plugins from a catalog", zh: "从目录中添加插件" },
      body: {
        en: "A plugin can add skills, commands and connections to other apps. You can see what it asks for before you turn it on.",
        zh: "插件可以添加技能、命令以及与其他应用的连接。启用之前，你可以看到它请求哪些能力。",
      },
      link: { href: "/plugins", label: { en: "See the plugins", zh: "查看插件" } },
      shot: { file: "plugins", alt: PLUGINS_COPY.desktopAlt },
    },
    {
      id: "models",
      wide: true,
      title: { en: "Use the model you already have", zh: "使用你已有的模型" },
      body: {
        en: "Connect a provider with its API key, or connect a model running on your own computer.",
        zh: "用 API 密钥连接提供商，或连接在你自己电脑上运行的模型。",
      },
      link: { href: "/models", label: { en: "See the models and providers", zh: "查看模型与提供商" } },
      shot: {
        file: "models-default",
        narrow: "models-start",
        alt: {
          en: "The Models settings in the desktop app, with the model for new sessions, the thinking level and one connected provider marked ready.",
          zh: "桌面应用的 Models 设置：新会话使用的模型、思考级别，以及一个标记为就绪的已连接提供商。",
        },
      },
    },
    {
      id: "permissions",
      title: { en: "Choose what it can do without asking", zh: "选择它无需询问就能做什么" },
      body: {
        en: "There are five settings. Ask checks with you before every edit and command, and Full Access runs tools without asking.",
        zh: "共有五个设置。Ask 会在每次修改和每条命令前询问你，Full Access 则无需询问就运行工具。",
      },
      shot: {
        file: "permissions-menu",
        alt: {
          en: "The Permissions menu, listing Ask, Accept Edits (selected), Plan, Auto-Review and Full Access, each with a one-line description.",
          zh: "Permissions 菜单，列出 Ask、Accept Edits（已选中）、Plan、Auto-Review 和 Full Access，每项都有一行说明。",
        },
      },
    },
  ] satisfies AppFeature[],

  downloadHeading: { en: "Download the desktop app", zh: "下载桌面应用" },

  accountHeading: { en: "What an account adds", zh: "账号能带来什么" },
  with: [
    {
      title: { en: "Shared conversations", zh: "共享对话" },
      body: { en: "Share a conversation with other people.", zh: "与其他人共享对话。" },
    },
    {
      title: { en: "Projects in your account", zh: "账号中的项目" },
      body: { en: "A project lives in your account instead of on one computer.", zh: "项目保存在你的账号中，而不是某一台电脑上。" },
    },
    {
      title: { en: "Cloud computers", zh: "云端计算机" },
      body: { en: "Send work to a cloud computer. Cloud computers are invite-only.", zh: "把任务交给云端计算机。云端计算机仅限受邀使用。" },
    },
    {
      title: { en: "An agent for a GitHub repository", zh: "照看 GitHub 仓库的智能体" },
      body: { en: "Let an agent look after a repository on GitHub while you are away.", zh: "让智能体在你离开时照看 GitHub 上的仓库。" },
    },
  ] satisfies AppRow[],

  closingTitle: { en: "Start with the terminal app", zh: "从终端应用开始" },
  closingBody: {
    en: "The terminal app and codewhale web run the same agent as the desktop app. The sign-in guide explains how accounts work.",
    zh: "终端应用和 codewhale web 与桌面应用运行同一个智能体。登录指南会说明账号的使用方式。",
  },
} as const;

export const WORKING_HERO = {
  shot: {
    file: "working",
    narrow: "working-close",
    alt: {
      en: "The desktop app with a session at work. The request is at the top, and below it the whale sits beside what the agent is doing.",
      zh: "桌面应用中一个正在进行的会话。请求在上方，下方是鲸鱼，旁边写着智能体正在做的事。",
    },
  },
  caption: { en: "A session at work in the desktop app.", zh: "桌面应用中正在进行的会话。" },
} as const satisfies { shot: AppShot; caption: LocalizedText };

export function appHero(media: DesktopMedia = desktopMedia()): { shot: AppShot; caption: LocalizedText } | null {
  if (hasDesktopShot(WORKING_HERO.shot.file, media)) return WORKING_HERO;
  return hasDesktopShot(APP_COPY.heroShot.file, media) ? { shot: APP_COPY.heroShot, caption: APP_COPY.heroCaption } : null;
}

export const APP_SHOTS: readonly AppShot[] = [APP_COPY.heroShot, ...APP_COPY.features.map((feature) => feature.shot)];

export function appShotsScope(locale: string, version: string | null = capturedVersion()): string {
  return version ? fill(pickText(APP_COPY.shotsScopeNext, locale), { version }) : pickText(APP_COPY.shotsScope, locale);
}

export function appFeatures(media: DesktopMedia = desktopMedia()): readonly AppFeature[] {
  return APP_COPY.features.filter((feature) => hasDesktopShot(feature.shot.file, media));
}

export function appHeaderCopy(locale: string, release: DesktopReleaseFact | null = DESKTOP_RELEASE) {
  const download = surfaceCapabilities("desktop", { desktopRelease: release }).download;
  const linux = download ? linuxDownloads(release) : null;
  const windows = download && linux ? windowsDownload(release) : null;
  const mac = download ? desktopDownloads(release)[0] : undefined;
  return {
    description: pickText(windows ? APP_COPY.metadataWithWindows.description : linux ? APP_COPY.metadataWithLinux.description : APP_COPY.metadata.description, locale),
    title: pickText(download ? APP_COPY.title : APP_COPY.titleNoDownload, locale),
    lede: pickText(download ? APP_COPY.lede : APP_COPY.ledeNoDownload, locale),
    notes: {
      mac: mac ? fill(pickText(APP_COPY.notes.mac, locale), { version: mac.version }) : "",
      linux: linux ? fill(pickText(APP_COPY.notes.linux, locale), { version: linux.version }) : "",
      other: pickText(windows ? APP_COPY.notes.otherWithWindows : linux ? APP_COPY.notes.otherWithLinux : APP_COPY.notes.other, locale),
    },
  };
}
