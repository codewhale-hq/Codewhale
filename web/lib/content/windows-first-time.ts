import type { DocsFirstTimeDict } from "../i18n/dictionaries/types";

const WINDOWS_FIRST_TIME = {
  en: {
    need: "The desktop app needs a Mac with macOS 13 or later, a Linux x64 computer or a Windows 11 x64 PC. The terminal app runs on a Mac, a Windows x64 PC or a Linux computer. Either way you need a project folder, and to get answers you need a model: an API key from a model provider, or Ollama running on your computer.",
    download: "Download the desktop app for macOS, Windows or Linux from [the install page](/install#desktop). It brings its own copy of the agent, so it does not need the terminal app.",
  },
  zh: {
    need: "桌面应用需要一台装有 macOS 13 或更高版本的 Mac、一台 Linux x64 电脑或一台 Windows 11 x64 电脑。终端应用可以在 Mac、Windows x64 电脑或 Linux 电脑上运行。无论用哪一个，你都需要一个项目文件夹；要得到回答，还需要一个模型：模型提供商的 API 密钥，或在你电脑上运行的 Ollama。",
    download: "从[安装页面](/install#desktop)下载 macOS、Windows 或 Linux 版桌面应用。它自带一份智能体，因此不需要终端应用。",
  },
} as const;

export function firstTimeWithWindows(page: DocsFirstTimeDict, locale: string): DocsFirstTimeDict {
  const copy = locale === "zh" ? WINDOWS_FIRST_TIME.zh : WINDOWS_FIRST_TIME.en;
  return {
    ...page,
    sections: page.sections.map((section) => {
      if (section.id === "what-you-need") return { ...section, blocks: [{ p: copy.need }, ...section.blocks.slice(1).filter((block) => !("note" in block))] };
      if (section.id === "desktop-app") return { ...section, blocks: [{ p: copy.download }, ...section.blocks.slice(1)] };
      return section;
    }),
  };
}
