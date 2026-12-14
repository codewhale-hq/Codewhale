/**
 * app-page.ts — the copy for /app, the page about the desktop app and the
 * hosted browser app.
 *
 * TRUTH CONTRACT: the desktop app is released, and its platforms and downloads
 * are rendered from data/desktop-published-release.json, never typed here. The
 * hosted browser app is not open yet. The terminal and the local browser
 * client (codewhale web) are released and need no account. Nothing here names
 * prices, plans, hours, dates or an auth vendor, and the page never links to
 * the hosted app itself.
 */

import type { DesktopShotId } from "@/components/desktop-shot";
import { DESKTOP_RELEASE, desktopDownloads, linuxDownloads, type DesktopReleaseFact } from "../desktop-release";
import { fill, pickText } from "../i18n/dictionaries";
import { surfaceCapabilities } from "../surface-states";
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
    title: { en: "Desktop and browser apps · Codewhale", zh: "桌面与浏览器应用 · Codewhale" },
    description: {
      en: "The Codewhale desktop app is built on the same agent you can read, and it is available for macOS. The terminal and the local browser client are released too.",
      zh: "Codewhale 桌面应用基于同一个可读智能体构建，现已提供 macOS 版。终端与本地浏览器客户端也已发布。",
    },
  },
  metadataWithLinux: {
    description: {
      en: "The Codewhale desktop app is built on the same agent you can read, and it is available for macOS and Linux. The terminal and the local browser client are released too.",
      zh: "Codewhale 桌面应用基于同一个可读智能体构建，现已提供 macOS 和 Linux 版。终端与本地浏览器客户端也已发布。",
    },
  },
  title: {
    en: "Run several sessions and review each change.",
    zh: "并排运行多个会话，逐一审阅每处修改。",
  },
  lede: {
    en: "Each session keeps its own conversation. When a task finishes, the review panel shows each file it changed, and you stage, discard or commit from there.",
    zh: "每个会话都有自己的对话。任务完成后，审阅面板会显示它修改的每个文件，你可以在那里暂存、丢弃或提交。",
  },
  titleNoDownload: {
    en: "The desktop app is built on the same agent you can read.",
    zh: "桌面应用基于同一个可读智能体构建。",
  },
  ledeNoDownload: {
    en: "It runs the same engine as the terminal, so the app and the terminal share one agent.",
    zh: "它与终端运行同一个引擎，因此应用与终端共用同一个智能体。",
  },
  notes: {
    mac: { en: "Version {version} for macOS 13 or later. No account needed.", zh: "{version} 版，适用于 macOS 13 或更高版本。无需账号。" },
    linux: { en: "Version {version} for Linux x64. No account needed.", zh: "{version} 版，适用于 Linux x64。无需账号。" },
    other: { en: "For macOS 13 or later. No account needed.", zh: "适用于 macOS 13 或更高版本。无需账号。" },
    otherWithLinux: { en: "For macOS 13 or later and Linux x64. No account needed.", zh: "适用于 macOS 13 或更高版本和 Linux x64。无需账号。" },
  },
  surfaces: {
    desktop: { en: "Desktop", zh: "桌面端" },
    browser: { en: "Browser app", zh: "浏览器应用" },
  },
  actions: {
    install: { en: "Install the terminal", zh: "安装终端版" },
    guide: { en: "Use codewhale web today", zh: "现在就用 codewhale web" },
    signIn: { en: "How sign-in works", zh: "登录方式" },
    downloads: { en: "See the downloads", zh: "查看下载" },
    allDownloads: { en: "All downloads and checksums", zh: "全部下载与校验和" },
    web: { en: "Use codewhale web", zh: "使用 codewhale web" },
  },
  guidePath: "/docs/web",

  shotsScope: {
    en: "These screens come from the released 0.10.5 desktop app for macOS, running its bundled engine and a real model, step-5 through StepFun.",
    zh: "以下画面来自已发布的 macOS 版 0.10.5 桌面应用，运行其内置引擎和真实模型：通过 StepFun 使用 step-5。",
  },
  heroShot: {
    file: "review",
    narrow: "review-panel",
    alt: {
      en: "The desktop app's review panel after a task finished: one changed file, core.py, with a diff that removes one line and adds one, under the Stage, Discard and Viewed controls.",
      zh: "任务完成后桌面应用的审阅面板：一个被修改的文件 core.py，差异中删除一行、新增一行，上方是 Stage、Discard 和 Viewed 控件。",
    },
  } satisfies AppShot,
  heroCaption: {
    en: "The review panel with the change from a finished task.",
    zh: "审阅面板中显示一项已完成任务的修改。",
  },
  features: [
    {
      id: "sessions",
      title: { en: "Several sessions work in one folder.", zh: "多个会话在同一个文件夹中工作。" },
      body: {
        en: "The session list groups them into the ones that need you, the ones that are ready and the ones that are idle, and it marks each session that is waiting for your answer.",
        zh: "会话列表会把它们分成需要你处理的、已就绪的和空闲的，并标出每个正在等你回答的会话。",
      },
      shot: {
        file: "session-list",
        alt: {
          en: "The session list of the desktop app with five sessions in one folder, grouped as Needs you, Ready and Idle; two of them are marked Needs you.",
          zh: "桌面应用的会话列表：同一个文件夹下有五个会话，按 Needs you、Ready 和 Idle 分组，其中两个标记为 Needs you。",
        },
      },
    },
    {
      id: "approval",
      wide: true,
      title: { en: "A command waits for your answer.", zh: "命令会等你回答。" },
      body: {
        en: "In Accept Edits, file edits go through and a command stops for you with the exact command in view. You choose Allow or Deny.",
        zh: "在 Accept Edits 模式下，文件修改会直接放行，命令则停下来等你，并显示完整命令。由你选择 Allow 或 Deny。",
      },
      shot: {
        file: "approval-bar",
        narrow: "approval-start",
        alt: {
          en: "The desktop app asking to run python3 -m unittest -v tests/test_core.py, with the note that it needs you to approve a command.",
          zh: "桌面应用请求运行 python3 -m unittest -v tests/test_core.py，并提示需要你批准这条命令。",
        },
      },
    },
    {
      id: "permissions",
      title: { en: "Set how much it may do without asking.", zh: "设定它无需询问可以做多少。" },
      body: {
        en: "Permissions has five settings. They run from Ask, which asks before every edit and command, to Full Access, which runs tools without asking.",
        zh: "Permissions 共有五个设置：从每次修改和每条命令都先询问的 Ask，到无需询问就运行工具的 Full Access。",
      },
      shot: {
        file: "permissions-menu",
        alt: {
          en: "The Permissions menu, listing Ask, Accept Edits (selected), Plan, Auto-Review and Full Access, each with a one-line description.",
          zh: "Permissions 菜单，列出 Ask、Accept Edits（已选中）、Plan、Auto-Review 和 Full Access，每项都有一行说明。",
        },
      },
    },
    {
      id: "models",
      wide: true,
      title: { en: "Use the model you already have.", zh: "使用你已有的模型。" },
      body: {
        en: "Connect a model provider with its API key, or a model running on your own computer. Settings shows each connected provider and the model a new session starts with.",
        zh: "用 API 密钥连接模型提供商，或连接在你自己电脑上运行的模型。设置中会显示每个已连接的提供商，以及新会话使用的模型。",
      },
      link: { href: "/models", label: { en: "See the models and providers", zh: "查看模型与提供商" } },
      shot: {
        file: "models-default",
        narrow: "models-start",
        alt: {
          en: "The desktop app's Models settings: the model for new sessions, the thinking level, and StepFun connected by API key and ready with step-5.",
          zh: "桌面应用的 Models 设置：新会话使用的模型、思考级别，以及已通过 API 密钥连接并以 step-5 就绪的 StepFun。",
        },
      },
    },
  ] satisfies AppFeature[],

  downloadHeading: { en: "Download the desktop app", zh: "下载桌面应用" },
  downloadScope: {
    en: "The macOS disk images are signed with a Developer ID and notarized by Apple. Each download file lists a SHA-256 checksum you can check it against.",
    zh: "macOS 磁盘映像使用 Developer ID 签名，并经过 Apple 公证。每个下载文件都列出 SHA-256 校验和，供你核对。",
  },

  accountHeading: { en: "With and without an account", zh: "有账号与没有账号" },
  accountScope: {
    en: "The app does not ask you to sign in up front. Where a control needs an account, it says so beside that control.",
    zh: "应用不会一开始就要求你登录。需要账号的控件会在旁边说明。",
  },
  withoutTitle: { en: "Works without an account", zh: "无需账号" },
  without: [
    {
      title: { en: "Your folders and conversations", zh: "你的文件夹与对话" },
      body: { en: "They stay on this computer.", zh: "它们保存在这台电脑上。" },
    },
    {
      title: { en: "Your own models", zh: "你自己的模型" },
      body: { en: "Use your own model keys or a local model.", zh: "使用你自己的模型密钥或本地模型。" },
    },
    {
      title: { en: "Plugins", zh: "插件" },
      body: { en: "Skills, connectors, hooks and the plugin bundles that carry them run on this computer with no sign-in.", zh: "技能、连接器、钩子以及携带它们的插件包都在这台电脑上运行，无需登录。" },
    },
    {
      title: { en: "The terminal and the local browser", zh: "终端与本地浏览器" },
      body: { en: "Both are released and need no account.", zh: "两者均已发布，无需账号。" },
    },
  ] satisfies AppRow[],
  withTitle: { en: "What an account adds", zh: "账号能带来什么" },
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
  signInNote: {
    en: "When sign-in is available and you have an account, the app opens your browser to finish signing in and then returns you to the app. Signing out leaves your folders, conversations and model keys in place.",
    zh: "当登录可用且你已有账号时，应用会打开浏览器完成登录，然后带你回到应用。退出登录后，你的文件夹、对话和模型密钥仍会保留。",
  },

  runsHeading: { en: "Where Codewhale runs today", zh: "Codewhale 目前在哪里运行" },
  runsSurface: { en: "Surface", zh: "平台" },
  runsState: { en: "State", zh: "状态" },
  runsDetail: { en: "What it means", zh: "说明" },

  closingDesktopTitle: { en: "The terminal runs the same agent.", zh: "终端运行的是同一个智能体。" },
  closingDesktopBody: {
    en: "Install the terminal app with one command, or run `codewhale web` to work in your browser on your own machine.",
    zh: "用一条命令安装终端应用，或运行 `codewhale web`，在你自己机器上的浏览器里工作。",
  },
  closingTitle: { en: "Start with the terminal today.", zh: "今天就从终端开始。" },
  closingBody: {
    en: "The terminal and codewhale web run the same agent the desktop app is built on. The sign-in guide explains how accounts work.",
    zh: "终端和 codewhale web 运行的，正是桌面应用所基于的智能体。登录指南会说明账户如何使用。",
  },
} as const;

export const APP_SHOTS: readonly AppShot[] = [APP_COPY.heroShot, ...APP_COPY.features.map((feature) => feature.shot)];

export function appHeaderCopy(locale: string, release: DesktopReleaseFact | null = DESKTOP_RELEASE) {
  const download = surfaceCapabilities("desktop", { desktopRelease: release }).download;
  const linux = download ? linuxDownloads(release) : null;
  const mac = download ? desktopDownloads(release)[0] : undefined;
  return {
    description: pickText(linux ? APP_COPY.metadataWithLinux.description : APP_COPY.metadata.description, locale),
    title: pickText(download ? APP_COPY.title : APP_COPY.titleNoDownload, locale),
    lede: pickText(download ? APP_COPY.lede : APP_COPY.ledeNoDownload, locale),
    notes: {
      mac: mac ? fill(pickText(APP_COPY.notes.mac, locale), { version: mac.version }) : "",
      linux: linux ? fill(pickText(APP_COPY.notes.linux, locale), { version: linux.version }) : "",
      other: pickText(linux ? APP_COPY.notes.otherWithLinux : APP_COPY.notes.other, locale),
    },
  };
}
