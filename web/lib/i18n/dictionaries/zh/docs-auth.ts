import type { DocsAuthDict } from "../types";

/** 「连接模型提供商」页的简体中文词典；与 `en/docs-auth.ts` 逐段对应。 */
export const docsAuth: DocsAuthDict = {
  metaTitle: "连接模型提供商 · Codewhale 文档",
  metaDescription:
    "为 Codewhale 接上模型：保存提供商密钥、查看当前使用的是哪把密钥，或者不用密钥直接运行本地模型。",
  bodyClassName: "text-ink-soft leading-[1.9] tracking-wide",
  title: "连接模型提供商",
  lede:
    "Codewhale 需要一个模型来回答问题。你可以为云端提供商保存一把密钥，也可以让它连接你本机运行的模型。费用由你直接付给提供商。",
  sections: [
    {
      id: "save-key",
      title: "保存提供商密钥",
      blocks: [
        {
          p: "先向提供商申请密钥。下面以 DeepSeek 为例。在提示符后粘贴密钥，输入内容不会回显。",
        },
        {
          code: `codewhale auth set --provider deepseek
codewhale auth status --provider deepseek`,
          lang: "终端",
        },
        {
          p: "`auth status` 显示正在使用的密钥来源。在脚本中，用 `--api-key-stdin` 从标准输入传入密钥。",
        },
        {
          p: "在终端应用中输入 `/connect`，选择提供商，按提示登录或保存密钥。用 `/model` 选择模型。在 0.10.6 中，在提供商列表中搜索 `vibe` 或输入 `/connect mistral`，即可选择输入 Mistral API 密钥，或用已安装的 Vibe 智能体开启新会话。Vibe 自行管理登录。",
        },
        {
          p: "在 0.10.6 中，输入 `/connect openai-codex` 即可使用 ChatGPT 登录。登录后再次输入该命令，可以使用当前账号、切换账号、重新授权或退出登录。退出前，Codewhale 会请你确认。",
        },
      ],
    },
    {
      id: "which-key",
      title: "弄清用的是哪把密钥",
      blocks: [
        { p: "内置提供商在官方地址使用 API 密钥时，按以下顺序取第一个匹配项。OAuth 和本地服务另有规则。" },
        {
          steps: [
            "命令行上的 `--api-key`，只对这一次运行生效。",
            "`~/.codewhale/config.toml` 中 `[providers.<name>]` 下的 `api_key`。",
            "该提供商设置中 `api_key_env` 指定的环境变量。",
            "`codewhale auth set` 写入的密钥存储。",
            "提供商自己的环境变量，例如 `DEEPSEEK_API_KEY`。",
          ],
        },
        {
          p: "更换密钥后如果仍然失败，先运行 `auth status`，再修改生效的来源或清除已保存的旧密钥。提供商的默认环境变量优先级最低。",
        },
        { code: "codewhale auth clear --provider deepseek", lang: "终端" },
        { note: "显示凭据来源不代表提供商已经接受该密钥。`doctor --json` 只做离线结构检查；`doctor --probe-api` 会连接所选服务，可能产生提供商用量。" },
        {
          p: "默认情况下，`auth set` 将密钥写入 `~/.codewhale/secrets/` 下权限为 0600 的私有文件。官方 Linux 下载包使用文件存储。如需使用 Linux 系统钥匙串，请选用支持 Secret Service 的 GNU 构建，设置 `CODEWHALE_SECRET_BACKEND=system`，然后运行 `codewhale auth status --provider deepseek` 查看 `secret store` 一行。",
        },
      ],
    },
    {
      id: "other-providers",
      title: "使用其他提供商或本地模型",
      blocks: [
        {
          p: "`codewhale auth list` 会列出各提供商报告的凭据状态。API 密钥路由使用 `codewhale auth set --provider <name>` 或文档指定的环境变量；OAuth 与本地路由有各自的设置方式。",
        },
        {
          p: "为其他托管提供商保存密钥，再选择它和模型：",
        },
        {
          code: `codewhale auth set --provider anthropic
codewhale --provider anthropic --model claude-sonnet-5-5`,
          lang: "终端",
        },
        {
          p: "你自己运行的服务（vLLM、SGLang、Ollama）默认无需 API 密钥。连接回环地址，再选择该服务提供的准确模型标签：",
        },
        {
          code: `codewhale --provider vllm --model <model-tag>`,
          lang: "终端",
        },
        {
          p: "[模型页面](/models) 列出了各家提供商、本地部署方式，以及如何在会话中切换模型。",
        },
      ],
    },
    {
      id: "account",
      title: "Codewhale 账号",
      blocks: [
        {
          p: "在 0.10.6 中，Codewhale 账号和模型提供商账号需要分别登录。使用云端计算机需要邀请。除非你明确选择共享，否则本地密钥会留在本机。",
        },
        {
          rows: [
            ["codewhale login", "在浏览器中用一次性验证码登录。"],
            ["codewhale account status", "查看当前配置档登录的是哪个账号。"],
            ["codewhale account logout", "移除当前配置档的登录会话。"],
          ],
          codeTerms: true,
        },
        {
          p: "登录会话按配置档和服务地址保存在 Codewhale 的私有密钥文件中。桌面版和旧版终端的登录方式见[登录 Codewhale](/docs/account)。",
        },
      ],
    },
  ],
  next: [
    {
      href: "/docs/guide",
      label: "开始第一个任务",
      note: "在项目里打开 Codewhale，交给它一件具体的事。",
    },
    {
      href: "/docs/modes",
      label: "设置模式与审批",
      note: "决定 Codewhale 运行命令之前是否先问你。",
    },
    {
      href: "/docs/trust",
      label: "了解哪些数据会离开本机",
      note: "提供商会收到什么、哪些留在本地，以及如何关闭用量统计。",
    },
  ],
  sourceNote:
    "来源文档：docs/INSTALL.md §8、docs/PROVIDERS.md、docs/CODEWHALE_AGENT.md · 修改时同步更新 docs-map.ts。",
};
