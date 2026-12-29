import type { ComputerUseDict } from "../types";

/**
 * Simplified-Chinese dictionary for `app/[locale]/computer-use/page.tsx` and
 * the Computer Use section of the install page. Product names, the menu
 * items Pause, Stop and Check for updates, and the macOS setting names stay
 * as the app shows them.
 */
export const computerUse: ComputerUseDict = {
  metaTitle: "Computer Use · macOS 与 Windows · Codewhale",
  metaDescription: "让智能体在 macOS 和 Windows 应用中工作。在 Mac 上，它工作时你可以继续使用电脑。下载 Computer Use 助手，或在 Codewhale 桌面应用中直接启用。",
  title: "Computer Use",
  lead: "让智能体在 macOS 和 Windows 应用中工作。在 Mac 上，它工作时你可以继续使用电脑。",
  publisher: "由 Codewhale 开发",
  download: "下载 Mac 版",
  downloadZip: "ZIP 压缩包（供应用内更新使用）",
  downloadWindows: "下载 Windows 版（x64 预览版）",
  windowsReceipt: "Windows SHA-256 校验和",
  requirements: "macOS 13.5+（Apple 芯片与 Intel）· Windows 11 x64 预览版",
  included: "各平台助手均自带 Node 运行环境。Codewhale 桌面应用也已内置 Computer Use，你也可以将独立助手连接到任意兼容的 MCP 宿主。",
  pendingTitle: "下载包准备中",
  pendingBody: "完成 Apple 公证和发布检查后，正式安装包将在此提供。",
  unavailableTitle: "暂时无法查询下载状态",
  unavailableBody: "请刷新页面重试，或通过下方链接查看已发布版本。",
  releases: "已发布版本",
  receipt: "下载校验信息",
  whatsNewTitle: "{version} 的新变化",
  whatsNewScope: "本次更新涵盖 macOS 测试版、未签名的 Windows x64 预览版和 Linux 实验版。",
  whatsNewItems: [
    { title: "输入前确认位置", body: "可以要求智能体只在指定的输入框或表格单元格中输入。无法确认位置时，智能体会停止操作。" },
    { title: "打开应用时查看界面", body: "打开应用时，可以同时获取屏幕截图和辅助功能树。" },
    { title: "检查 Mac 权限", body: "检查屏幕录制权限时不再截屏。如果 macOS 响应超时，权限状态会显示为未知。" },
    { title: "在 Windows 上后台操作", body: "Computer Use 优先使用辅助功能控件。部分操作仍会用到你的鼠标或键盘。" },
    { title: "在 Linux 上读取电子表格", body: "智能体可以读取可见单元格的值、当前选区和文本格式。" },
  ],
  whatsNewLimits: "同一批操作共用一个时限。若超时，请先检查哪些步骤已经执行，再决定是否重试。",
  setup: "设置 Computer Use",
  steps: [
    { title: "安装助手", body: "在 macOS 上，打开磁盘映像将 Codewhale Computer Use 拖入“应用程序”并启动。在 Windows 上，解压 x64 预览版 ZIP 并启动 Codewhale Computer Use.exe。" },
    { title: "检查权限", body: "在 macOS 上，使用设置按钮在系统设置中授予“辅助功能”和“屏幕录制”。在 Windows 上无需额外权限。" },
    { title: "连接智能体", body: "在 Codewhale 终端中打开 /plugin 并开启 Computer Use（需要 Node.js 20 或更高版本）。首次安装时，请在 Codewhale 验证下载文件后审核访问权限。如果没有这个开关，请按下方说明直连 MCP。" },
  ],
  controlsTitle: "随时掌握控制权",
  controlsBody: "标准模式无需逐个应用询问。你禁用的应用仍不可访问；Pause 暂停电脑操作，Stop computer use 结束当前会话，也可选择严格审批模式。",
  updateTitle: "由你决定何时更新",
  updateBody: "在 macOS 上可在应用中选择 Check for updates，校验下载、Codewhale 签名和 Apple 公证后再替换并保留旧版备份。在 Windows 上可下载最新 x64 预览版压缩包并核对 SHA-256 校验和。",
  help: "设置与故障排查",
  notes: "版本说明",
  demo: "查看后台检查演示",
  source: "在 GitHub 上查看",
  platforms: "macOS 应用已公证。Windows 11 x64 预览版未签名。Linux 为实验性支持，需从源码或 Docker 使用。在 Windows 和 Linux 上，部分操作会使用你真实的鼠标和键盘。",
  connectTitle: "直连 MCP",
  connectVersion: "Codewhale 0.10.2 内置较旧的 Computer Use 插件，安装目录中的同名条目不会将其升级。请通过 MCP 直接连接已安装的桌面助手。",
  connectLimit: "直连 MCP 只添加工具，不包含插件技能。如果插件已开启，请先运行 /plugin disable computer-use，以免重复加载工具。",
  connectRuntime: "macOS 应用和 Windows 预览版均自带 Node，无需另行安装。如果安装在其他位置，请将 APP 设为实际助手目录。",
  connectReload: "在正在运行的终端会话中执行 /mcp reload，然后输入：",
  connectPrompt: "使用 request_access 检查 Computer Use 权限。不要发送任何输入。",
  connectExpected: "检查回复中的 via: app、助手版本及缺少的权限。如果找不到助手，请停止并按设置提示操作。此步骤仅检查连接和权限。",
  connectGuide: "MCP 设置指南",
  contributeTitle: "一起改进 Computer Use",
  contributeBody: "完善文档，或测试应用操作流程并分享可复现的结果。",
  contributeGuide: "贡献指南",
  contributeIssue: "报告问题",
};
