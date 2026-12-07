import type { ComputerUseDict } from "../types";

/**
 * Simplified-Chinese dictionary for `app/[locale]/computer-use/page.tsx` and
 * the Computer Use section of the install page. Product names, the menu
 * items Pause, Stop and Check for updates, and the macOS setting names stay
 * as the app shows them.
 */
export const computerUse: ComputerUseDict = {
  metaTitle: "Computer Use · macOS 与 Windows · Codewhale",
  metaDescription: "让智能体在 macOS 和 Windows 应用中后台操作，你可以继续使用电脑。下载 Computer Use 助手，或在 Codewhale 桌面应用中直接启用。",
  title: "Computer Use",
  lead: "让智能体在 macOS 和 Windows 应用中工作，你可以继续使用电脑。",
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
  setup: "设置 Computer Use",
  steps: [
    { title: "安装助手", body: "在 macOS 上，打开磁盘映像将 Codewhale Computer Use 拖入“应用程序”并启动。在 Windows 上，解压 x64 预览版 ZIP 并启动 Codewhale Computer Use.exe（或在 Codewhale 桌面应用中直接开启内置 Computer Use）。" },
    { title: "检查权限", body: "在 macOS 上，使用设置按钮在系统设置中授予“辅助功能”和“屏幕录制”。在 Windows 上无需额外系统权限，可通过托盘控制面板或迷你预览随时监控和控制会话。" },
    { title: "连接智能体", body: "选择下方的 macOS 或 Windows MCP 设置命令。兼容 MCP Apps 的宿主（包括 Codewhale 桌面应用和 codewhale web）会自动在对话和侧边面板中渲染实时容器视口，并提供置前、后台、Pause、Live、Refresh 和 Stop 控制。" },
  ],
  controlsTitle: "随时掌握控制权",
  controlsBody: "标准模式在后台运行，无需逐个应用询问。你禁用的应用仍不可访问；Pause 暂停电脑操作，Stop computer use 结束当前会话，也可选择严格审批模式。已发布版本现已内置 macOS 按窗口 ScreenCaptureKit 共享与虚拟显示器停靠、Windows 11 PrintWindow 后台窗口采集与 UIA 无障碍控制，以及双平台统一的实时 MCP App 视口。",
  updateTitle: "由你决定何时更新",
  updateBody: "在 macOS 上可在应用中选择 Check for updates，校验下载、Codewhale 签名和 Apple 公证后再替换并保留旧版备份。在 Windows 上可下载最新 x64 预览版压缩包并核对 SHA-256 校验和。",
  help: "设置与故障排查",
  notes: "版本说明",
  demo: "查看后台检查演示",
  source: "在 GitHub 上查看",
  platforms: "已发布版本包含经过 Apple 公证的通用 macOS 应用和未签名的 Windows 11 x64 原生桌面预览版（支持 PrintWindow 后台采集、UIA 控件、稳定 Win11 输入和实时 MCP App 视口），市场插件同时支持 macOS 与 Windows。Linux 可通过实验性源码或 Docker 方式使用。",
  connectTitle: "连接 Codewhale",
  connectVersion: "Codewhale 0.10.2 内置较旧的 Computer Use 插件，安装目录中的同名条目不会将其升级。请通过 MCP 直接连接已安装的桌面助手。",
  connectLimit: "直接连接 MCP 只添加工具，不包含插件技能。请勿与旧版内置插件同时使用；如果该插件已启用，请先运行 /plugin disable computer-use。",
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
