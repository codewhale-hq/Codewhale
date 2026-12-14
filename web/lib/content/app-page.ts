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
import { DESKTOP_RELEASE, linuxDownloads, type DesktopReleaseFact } from "../desktop-release";
import { pickText } from "../i18n/dictionaries";
import { surfaceCapabilities } from "../surface-states";
import type { LocalizedText } from "./vocabulary";

export interface AppShot {
  file: DesktopShotId;
  alt: LocalizedText;
  caption: LocalizedText;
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
  ledeWithLinux: {
    en: "It runs the same engine as the terminal, so the app and the terminal share one agent. The macOS and Linux apps are available to download below, and the browser app is not open yet.",
    zh: "它与终端运行同一个引擎，因此应用与终端共用同一个智能体。macOS 和 Linux 版可在下方下载，浏览器应用尚未开放。",
  },
  title: {
    en: "The desktop app is built on the same agent you can read.",
    zh: "桌面应用基于同一个可读智能体构建。",
  },
  lede: {
    en: "It runs the same engine as the terminal, so the app and the terminal share one agent. The macOS app is available to download below, and the browser app is not open yet.",
    zh: "它与终端运行同一个引擎，因此应用与终端共用同一个智能体。macOS 版可在下方下载，浏览器应用尚未开放。",
  },
  surfaces: {
    desktop: { en: "Desktop", zh: "桌面端" },
    browser: { en: "Browser app", zh: "浏览器应用" },
  },
  actions: {
    install: { en: "Install the terminal", zh: "安装终端版" },
    guide: { en: "Use codewhale web today", zh: "现在就用 codewhale web" },
    signIn: { en: "How sign-in works", zh: "登录方式" },
  },
  guidePath: "/docs/web",

  shotsHeading: { en: "What the desktop app looks like", zh: "桌面应用长什么样" },
  shotsScope: {
    en: "These screens come from the released 0.10.5 desktop app for macOS, running its bundled engine and a real model, step-5 through StepFun.",
    zh: "以下画面来自已发布的 macOS 版 0.10.5 桌面应用，运行其内置引擎和真实模型：通过 StepFun 使用 step-5。",
  },
  shots: [
    {
      file: "review",
      alt: {
        en: "The desktop app with the session list on the left, a finished task in the middle that explains the cause and the fix and shows 3 tests passing, and on the right the review panel showing the change to core.py with Stage, Discard, Viewed, and Commit and history.",
        zh: "桌面应用：左侧是会话列表，中间是一项已完成的任务，说明了原因和修复并显示 3 个测试通过；右侧审阅面板显示对 core.py 的修改，以及 Stage、Discard、Viewed 和 Commit and history。",
      },
      caption: {
        en: "A finished task with its change open in the review panel. You can stage the change, mark it viewed and commit from the same panel.",
        zh: "一项已完成的任务，修改在审阅面板中打开。你可以在同一面板中暂存修改、标记为已查看并提交。",
      },
    },
    {
      file: "approval",
      alt: {
        en: "The desktop app asking to run python3 -m unittest on tests/test_core.py, with Allow and Deny, after a task to fix a failing test edited tally/core.py in Accept Edits.",
        zh: "桌面应用请求运行针对 tests/test_core.py 的 python3 -m unittest，提供 Allow 和 Deny 按钮；此前，一项修复失败测试的任务已在 Accept Edits 模式下修改了 tally/core.py。",
      },
      caption: {
        en: "Accept Edits lets most file edits through without asking; the test command waits for your answer with the exact command in view.",
        zh: "Accept Edits 模式会直接放行大多数文件修改；测试命令则等待你的回答，并展示完整命令。",
      },
    },
    {
      file: "permissions",
      alt: {
        en: "The Permissions menu open above the composer, listing Ask, Accept Edits (selected), Plan, Auto-Review and Full Access, each with a one-line description.",
        zh: "输入框上方打开的 Permissions 菜单，列出 Ask、Accept Edits（已选中）、Plan、Auto-Review 和 Full Access，每项都有一行说明。",
      },
      caption: {
        en: "The Permissions menu sets what the agent may do without asking, with one line on what each mode allows.",
        zh: "Permissions 菜单决定智能体无需询问即可做什么，每种模式都有一行说明。",
      },
    },
    {
      file: "sessions",
      alt: {
        en: "The desktop app with five sessions in the tally folder, grouped as Needs you, Ready and Idle, two of them marked Needs you, and the open session showing its finished three-point explanation of the project.",
        zh: "桌面应用中 tally 文件夹下的五个会话，按 Needs you、Ready 和 Idle 分组，其中两个标记为 Needs you；打开的会话显示它已完成的三点项目说明。",
      },
      caption: {
        en: "Several sessions work in the same folder, and the list shows which ones need you.",
        zh: "多个会话在同一个文件夹中工作，列表会显示哪些需要你处理。",
      },
    },
  ] satisfies AppShot[],

  accountHeading: { en: "What works without an account, and what an account adds", zh: "无需账号可用的功能，以及账号能带来什么" },
  accountScope: {
    en: "The app does not ask you to sign in up front. Where a control needs an account, it says so beside that control. Sign-in is not available in every build yet.",
    zh: "应用不会一开始就要求你登录。需要账号的控件会在旁边说明。并非所有版本都已提供登录。",
  },
  withoutTitle: { en: "Works without an account", zh: "无需账号" },
  without: [
    {
      title: { en: "Your folders and conversations", zh: "你的文件夹与对话" },
      body: { en: "They stay on this computer, and signing out leaves them in place.", zh: "它们保存在这台电脑上，退出登录后仍然保留。" },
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
      title: { en: "Agents that keep going", zh: "持续工作的智能体" },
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

  closingTitle: { en: "Start with the terminal today.", zh: "今天就从终端开始。" },
  closingBody: {
    en: "The terminal and codewhale web run the same agent the desktop app is built on. The sign-in guide explains how accounts work.",
    zh: "终端和 codewhale web 运行的，正是桌面应用所基于的智能体。登录指南会说明账户如何使用。",
  },
} as const;

export function appHeaderCopy(locale: string, release: DesktopReleaseFact | null = DESKTOP_RELEASE) {
  const linux = surfaceCapabilities("desktop", { desktopRelease: release }).download && linuxDownloads(release) !== null;
  return {
    description: pickText(linux ? APP_COPY.metadataWithLinux.description : APP_COPY.metadata.description, locale),
    lede: pickText(linux ? APP_COPY.ledeWithLinux : APP_COPY.lede, locale),
  };
}
