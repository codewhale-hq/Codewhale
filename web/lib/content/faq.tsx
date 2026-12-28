import Link from "next/link";
import { AUTO_ROUTING_COPY } from "./faq-routing";
import { GETTING_STARTED_STEPS } from "./getting-started";
import { releaseView } from "../capabilities";
import { desktopDownloads, linuxDownloads, windowsDownload } from "../desktop-release";
import { FACTS } from "../facts.generated";

const RELEASED = releaseView(FACTS);
const ROUTES = RELEASED.counts?.providerRoutes ?? null;
const RELEASE_TAG = FACTS.latestPublishedRelease?.tag ?? "";
const DESKTOP = desktopDownloads().length > 0;
const DESKTOP_LINUX = linuxDownloads() !== null;
const DESKTOP_WINDOWS = windowsDownload() !== null;
import { pickText } from "../i18n/dictionaries";

interface FaqItem {
  q: string;
  a: React.ReactNode;
}

/** `p` prefixes a site path with the reader's locale. */
type SitePath = (path: string) => string;

export const faqEn = (p: SitePath): FaqItem[] => [
  {
    q: "What is Codewhale?",
    a: (
      <>
        Codewhale is an open-source agent for building apps and tools, automating workflows, and working across files, terminal commands and connected apps. Add tools through plugins and MCP servers, or use APIs from your own scripts. Each service needs its own setup and authentication. Use the model APIs you already have or local and self-hosted inference. {DESKTOP
          ? <>Start it by opening the desktop app or by running <code className="inline">codewhale</code> in a terminal, and choose the access and approvals for its work.</>
          : <>Start it with <code className="inline">codewhale</code> and choose the access and approvals for its work.</>} Use <code className="inline">/connect</code> to choose your provider or local model.
      </>
    ),
  },
  {
    q: "How do I install Codewhale?",
    a: (
      <>
        {DESKTOP && (
          <p className="mb-2">
            On a Mac{DESKTOP_LINUX ? " or a Linux x64 computer" : ""}, download the desktop app from the <Link href={p("/install#desktop")} className="body-link">install page</Link>, or install the terminal app if you prefer it. {DESKTOP_WINDOWS ? "The desktop app is also available for Windows 11 on x64." : "Codewhale Desktop has no Windows download. On Windows, install the terminal app."}
          </p>
        )}
        <p className="mb-2">{DESKTOP ? "The terminal app's published channels differ in timing and platform support:" : "Published channels differ in timing and platform support:"}</p>
        <pre tabIndex={0} className="code-block mb-2">
{`# GitHub release binaries (recommended on macOS / Linux)
${GETTING_STARTED_STEPS[0].commands[0]}

# npm alternative — no Rust toolchain needed
npm install -g codewhale

# Cargo (needs Rust 1.98+; installs the codewhale command)
cargo install codewhale-cli --locked

# Homebrew on Linux (tap; tested on Ubuntu)
brew install Hmbown/deepseek-tui/codewhale

# Direct download
# https://github.com/codewhale-hq/Codewhale/releases`}
        </pre>
        <p>
          Run <code className="inline">codewhale</code> to start. First run creates <code className="inline">~/.codewhale/</code> automatically.
          Android arm64 / Termux is preview support: npm works only when the
          selected package version has matching Android assets in its GitHub Release.
          See the <Link href={p("/install")} className="body-link">full install guide</Link> for China mirrors, Docker, and troubleshooting.
        </p>
      </>
    ),
  },
  {
    q: "How much does Codewhale cost?",
    a: (
      <>
        The agent and the terminal app are free and MIT licensed.{DESKTOP ? " The desktop app is free to download." : null} With your own API key you pay the provider directly; a model you run yourself needs no key.
        Keys are stored locally unless you choose to share them with cloud computers. Check the footer or <code className="inline">/cost</code> for a session estimate. In 0.10.6, run <code className="inline">codewhale stats</code> to see compaction costs and tool failures. Missing prices stay unknown.
      </>
    ),
  },
  {
    q: "I use Claude Code, Cursor, or Copilot. What carries over?",
    a: (
      <>
        Codewhale reads <code className="inline">AGENTS.md</code> on its own. Instruction files written for other tools, such as <code className="inline">CLAUDE.md</code>, <code className="inline">.cursorrules</code> or <code className="inline">.github/copilot-instructions.md</code>, load only when you opt in with <code className="inline">project_instruction_imports = [&quot;claude&quot;]</code> (or <code className="inline">&quot;cursor&quot;</code>, <code className="inline">&quot;cline&quot;</code>, <code className="inline">&quot;windsurf&quot;</code>, <code className="inline">&quot;copilot&quot;</code>, <code className="inline">&quot;all&quot;</code>), and Codewhale warns when it finds one it did not load.
        <code className="inline">/import-claude</code> prepares an import of your Claude Code settings and MCP servers for you to review. <code className="inline">/plugin install</code> accepts Claude Code plugins containing skills, commands, agent profiles and MCP servers, and refuses plugins that need hooks or LSP servers.
        See <Link href={p("/docs/claude-code")} className="body-link">Move from Claude Code</Link>.
      </>
    ),
  },
  {
    q: "Which operating systems does Codewhale run on?",
    a: (
      <>
        {DESKTOP && `The desktop app is available for macOS 13 or later on Apple silicon and Intel${DESKTOP_LINUX ? ", and for Linux x64" : ""}. ${DESKTOP_WINDOWS ? "The desktop app is also available for Windows 11 on x64." : "Codewhale Desktop has no Windows download. On Windows, install the terminal app."} `}
        {DESKTOP ? "The terminal app's release binaries" : "Release binaries"} cover Linux, macOS and Windows on x64 and arm64; the Linux binaries are static (musl). Android arm64 / Termux is a preview. Windows on ARM and early Windows 10 (1607) were not tested on real devices for 0.10.6.
        The OS command sandbox is Seatbelt on macOS and bubblewrap on Linux when it is installed. Windows has no OS sandbox yet, and Full Access turns the sandbox off on every platform.
        See the <Link href={p("/install")} className="body-link">install guide</Link> for each platform.
      </>
    ),
  },
  {
    q: "Can I use Codewhale from VS Code?",
    a: (
      <>
        Yes. CodeWhale GUI (VS Code) is the community-maintained graphical frontend for the same engine: agent chat, threads, and file changes in a VS Code sidebar, over the local Runtime you already run. Install it from the <a href="https://marketplace.visualstudio.com/items?itemName=HengQuWorld.brotherwhale-vscode" className="body-link">VS Code Marketplace</a>; the source is on <a href="https://github.com/HengQuWorld/CodeWhale-VSCode" className="body-link">GitHub</a>.
      </>
    ),
  },
  {
    q: "Is Codewhale the same as DeepSeek TUI? What about the rename?",
    a: (
      <>
        Yes. Codewhale is the new name for what was previously called DeepSeek TUI.
        Use <code className="inline">codewhale</code> or its short alias <code className="inline">codew</code> where installed.
        On first launch, 0.10.6 moves legacy files from <code className="inline">~/.deepseek/</code> to <code className="inline">~/.codewhale/</code> and preserves existing files in the new folder.
        You can still use DeepSeek. Choose it with <code className="inline">/connect</code>.
      </>
    ),
  },
  {
    q: "How do I set my API key?",
    a: (
      <>
        <pre tabIndex={0} className="code-block mb-2">
{`# Method 1: Environment variable
export DEEPSEEK_API_KEY=sk-...

# Method 2: Saved key (recommended — survives shell restarts)
codewhale auth set --provider deepseek     # prompts for the key
# scripted: pipe it in with --api-key-stdin

# Check what's active:
codewhale auth status    # shows the active credential source
codewhale doctor         # offline configuration checks`}
        </pre>
        <p>
          A saved key takes priority over the provider’s default environment variable. Check any <code className="inline">api_key_env</code> setting before changing the saved key. Avoid putting a key in shell history.
          Use <code className="inline">codewhale auth clear --provider deepseek</code> to remove a saved key.
        </p>
        <p>
          To test a live connection, run <code className="inline">codewhale doctor --probe-api</code> for your hosted provider or <code className="inline">codewhale doctor --probe-local</code> for a local endpoint. A hosted probe may incur charges. The local probe may start a managed local service.
        </p>
      </>
    ),
  },
  {
    q: "Which providers does Codewhale support?",
    a: (
      <>
        <p className="mb-2">{ROUTES !== null ? `Release ${RELEASE_TAG} declares ${ROUTES} built-in provider routes:` : "The built-in provider routes include:"}</p>
        <ul className="list-disc pl-5 space-y-1 text-sm text-ink-soft mb-3">
          <li><strong>DeepSeek</strong> — native API route, reasoning streaming, cache metrics, and thinking effort control.</li>
          <li><strong>Anthropic, OpenAI and Google</strong> — your own API account or plan for each, switchable per session.</li>
          <li><strong>Any OpenAI-compatible endpoint</strong> — gateways and servers you host yourself, through the <code className="inline">openai</code> provider with a custom <code className="inline">base_url</code>.</li>
          <li><strong>{ROUTES !== null ? `${ROUTES - 5} more routes` : "More routes"}</strong> — including xAI, Mistral AI, Moonshot/Kimi, Z.ai, MiniMax, StepFun, Volcengine Ark, Baidu Qianfan, Model Studio, NVIDIA NIM, Fireworks AI, Together AI, DeepInfra, SiliconFlow, Novita AI, Hugging Face, OpenRouter, and the keyless local endpoints SGLang, vLLM and Ollama. <Link href={p("/models")} className="body-link">The full list is generated from the provider registry</Link>.</li>
        </ul>
        <p>
          Set the corresponding env var (e.g. <code className="inline">ANTHROPIC_API_KEY</code>) and your provider in <code className="inline">~/.codewhale/config.toml</code>.
          Self-hosted OpenAI-compatible endpoints are supported through the provider config.
        </p>
      </>
    ),
  },
  {
    q: "How do I use a gateway or custom endpoint?",
    a: (
      <>
        <p className="mb-2">
          The <code className="inline">ollama</code>, <code className="inline">vllm</code> and <code className="inline">sglang</code> providers are built in. For any other OpenAI-compatible server, use the <code className="inline">openai</code> provider with your endpoint. Put the provider and model before the provider table in <code className="inline">~/.codewhale/config.toml</code>:
        </p>
        <pre tabIndex={0} className="code-block mb-2">
{`# ~/.codewhale/config.toml
provider = "openai"
default_text_model = "your-model-id"

[providers.openai]
api_key = "YOUR_API_KEY"
base_url = "https://your-gateway.example/v1"`}
        </pre>
        <p>
          The model ID is whatever the gateway expects. Pick the route with <code className="inline">--provider openai</code> or the top-level <code className="inline">provider</code> key.
        </p>
      </>
    ),
  },
  {
    q: "What are Plan and Work modes?",
    a: (
      <>
        <ul className="list-disc pl-5 space-y-2 text-sm text-ink-soft">
          <li><strong>Plan</strong>: Read-only investigation. Codewhale can grep, read files, list directories, and perform permitted research, but refuses file edits and shell commands.</li>
          <li><strong>Work</strong>: Interactive work with files, commands, and connected tools. Tool availability and approval prompts follow your active configuration and permission posture.</li>
        </ul>
        <p className="mt-2">
          In the 0.10.6 terminal, press <kbd className="font-mono text-xs px-1.5 py-0.5 hairline-t hairline-b hairline-l hairline-r">Shift+Tab</kbd> to change permissions. Ask → Accept Edits → Plan → Auto-Review → Full Access. Plan switches modes. All other options use Work. <kbd className="font-mono text-xs px-1.5 py-0.5 hairline-t hairline-b hairline-l hairline-r">Tab</kbd> completes commands, file mentions, and suggestions without changing modes. The old command <code className="inline">/mode operate</code> selects Work.
        </p>
      </>
    ),
  },
  {
    q: pickText(AUTO_ROUTING_COPY.question, "en"),
    a: pickText(AUTO_ROUTING_COPY.answer, "en"),
  },
  {
    q: "Is my code safe? What sandboxing does Codewhale use?",
    a: (
      <>
        Local sessions run on this computer. Cloud tasks and shared sessions send data to the service.
        Codewhale counts usage by default and says so at first launch. Each report
        carries a random install id that is replaced every 90 days, so reports are
        not anonymous.
        Turning it off is a saved choice that later versions keep; showing the notice
        never records any acceptance on your behalf. While on, a
        session posts aggregate session, feature, and error counts
        and closed enums to a first-party endpoint at telemetry.codewhale.net,
        a Cloudflare Worker whose full source is in the repository. Its storage has no IP,
        country, or geo column, records no request logs,
        and retains records for three months. Optional PostHog forwarding, only for
        eligible legacy schema-3 and schema-2 batches, requires separate operator
        configuration and verified IP-safe egress; its retention is a separate
        project setting. Source support does not establish activation. Set{" "}
        <code className="inline">telemetry_endpoint = &quot;&quot;</code> to stay
        enabled and contact nobody. It never carries conversations, code, prompts,
        files, file/repo/branch names, model content, credentials, or a per-turn or
        per-tool timeline (see the{" "}
        <a href="https://github.com/codewhale-hq/Codewhale/blob/main/docs/TELEMETRY.md" className="body-link">telemetry schema</a>;
        off with <code className="inline">codewhale config set telemetry false</code>
        or <code className="inline">CODEWHALE_TELEMETRY=0</code>). There is no
        mandatory hosted relay. The hosted
        provider you select receives the prompt, project context, tool definitions,
        and tool results required for that turn. Use a loopback local-model route to
        keep model inference local.
        OS command sandboxing is platform-specific: Codewhale uses <strong>Seatbelt</strong> on macOS when available. On Linux it uses <strong>bubblewrap</strong> by default whenever <code className="inline">/usr/bin/bwrap</code> is installed and a probe shows it works; <code className="inline">prefer_bwrap = false</code> opts out. Otherwise commands have no Codewhale OS wrapper. Windows currently reports no OS sandbox.
        File tools start inside the workspace. Check <code className="inline">/trust</code> before granting wider access. Shell commands and MCP servers have separate limits.
        Permission posture is configurable per session.
      </>
    ),
  },
  {
    q: "How do MCP servers work?",
    a: (
      <>
        Codewhale is a bidirectional MCP client and server. Define servers in <code className="inline">~/.codewhale/mcp.json</code>.
        Tools appear as <code className="inline">mcp_&lt;server&gt;_&lt;tool&gt;</code>. You can also expose Codewhale as an MCP server with <code className="inline">codewhale serve --mcp</code>.
        See the <Link href={p("/docs/mcp")} className="body-link">docs page</Link> for configuration examples.
      </>
    ),
  },
  {
    q: "How do I contribute?",
    a: (
      <>
        No CLA required. Open a Contribution issue with a design, a failing test, or a link to your branch or patch; a maintainer brings it onto main, runs the checks, and credits you as author or co-author.
        The maintainer reads everything personally. Start with issues labeled <code className="inline">good first issue</code>.
        See the <Link href={p("/contribute")} className="body-link">contribute page</Link> and <a href="https://github.com/codewhale-hq/Codewhale/blob/main/CONTRIBUTING.md" className="body-link">CONTRIBUTING.md</a>.
      </>
    ),
  },
  {
    q: "I'm in China — how do I install? Downloads are slow.",
    a: (
      <>
        Use mirror registries:
        <pre tabIndex={0} className="code-block my-2">
{`# npm mirror
npm config set registry https://registry.npmmirror.com
npm install -g codewhale

# Cargo mirror (Tsinghua TUNA)
# Add to ~/.cargo/config.toml:
[source.crates-io]
replace-with = "tuna"
[source.tuna]
registry = "sparse+https://mirrors.tuna.tsinghua.edu.cn/crates.io-index/"`}
        </pre>
        <p>
          Prebuilt binaries are also available from <a href="https://github.com/codewhale-hq/Codewhale/releases" className="body-link">GitHub Releases</a>.
          A maintained CNB mirror covers its documented targets; no Gitee mirror is advertised until one exists.
        </p>
      </>
    ),
  },
  {
    q: "Is codewhale.net the official site? What about mirrors?",
    a: (
      <>
        <p className="mb-2">
          <strong>codewhale.net</strong> and <strong>www.codewhale.net</strong> are the
          official Codewhale sites, deployed on Cloudflare. The website source is open
          and lives under <code className="inline">web/</code> in the{" "}
          <code className="inline">codewhale-hq/Codewhale</code> repository — anyone can
          self-deploy it as a mirror.
        </p>
        <p className="mb-2">
          All official releases and SHA-256 checksums are distributed exclusively through{" "}
          <a href="https://github.com/codewhale-hq/Codewhale/releases" className="body-link">GitHub Releases</a>.
          The npm package downloads verified binaries from GitHub Releases.
        </p>
        <p className="mb-2">
          A CNB mirror is maintained for users who cannot reliably reach GitHub
          (<Link href={p("/install")} className="body-link">docs/CNB_MIRROR.md</Link>).
          Cargo users can use the TUNA mirror for faster downloads in China.
        </p>
        <p>
          Self-deployed website copies, mirror sites, and third-party packages are not
          controlled by the Codewhale project. Verify download sources and checksums.
        </p>
      </>
    ),
  },
  {
    q: "Why is token consumption so high? / Why is cache hit rate low?",
    a: pickText(AUTO_ROUTING_COPY.cache, "en"),
  },
  {
    q: "How do I update Codewhale?",
    a: (
      <>
        <pre tabIndex={0} className="code-block mb-2">
{`# Installer or release-binary installs
codewhale update --check
codewhale update
codewhale --version

# npm (codewhale update refuses npm installs)
npm install -g codewhale@latest

# Cargo
cargo install codewhale-cli --locked --force

# Homebrew tap
brew update && brew upgrade codewhale`}
        </pre>
        <p>
          If you used a package manager, update with the same one and check the result with <code className="inline">codewhale --version</code>.
          If a mirror is lagging, download directly from <a href="https://github.com/codewhale-hq/Codewhale/releases" className="body-link">GitHub Releases</a>.
        </p>
      </>
    ),
  },
];

export const faqZh = (p: SitePath): FaqItem[] => [
  {
    q: "Codewhale 是什么？",
    a: (
      <>
        Codewhale 是一个开源智能体，用于构建应用和工具、自动化工作流，并在文件、终端命令和已连接的应用之间完成任务。通过插件和 MCP 服务添加工具，或在自己的脚本中使用 API。每项服务都需要单独配置并完成身份验证。使用你已有的模型 API，或连接本地、自托管推理服务。{DESKTOP
          ? <>打开桌面应用，或在终端中运行 <code className="inline">codewhale</code> 启动，并设定访问范围和审批方式。</>
          : <>运行 <code className="inline">codewhale</code> 启动，并设定访问范围和审批方式。</>}用 <code className="inline">/connect</code> 选择提供商或本地模型。
      </>
    ),
  },
  {
    q: "如何安装 Codewhale？",
    a: (
      <>
        {DESKTOP && (
          <p className="mb-2">
            在 Mac{DESKTOP_LINUX ? " 或 Linux x64 电脑" : " "}上，可以从<Link href={p("/install#desktop")} className="body-link">安装页面</Link>下载桌面应用；如果你更喜欢终端，也可以安装终端应用。{DESKTOP_WINDOWS ? "桌面应用也提供适用于 x64 的 Windows 11 版本。" : "Codewhale Desktop 没有 Windows 版下载。在 Windows 上，请安装终端应用。"}
          </p>
        )}
        <p className="mb-2">{DESKTOP ? "终端应用各发布渠道的更新时间与平台覆盖各不相同：" : "已发布渠道的更新时间与平台覆盖各不相同："}</p>
        <pre tabIndex={0} className="code-block mb-2">
{`# GitHub Releases 二进制（macOS / Linux 推荐方式）
${GETTING_STARTED_STEPS[0].commands[0]}

# npm 其他方式 — 无需 Rust 工具链
npm install -g codewhale

# Cargo（需要 Rust 1.98+；安装 codewhale 命令）
cargo install codewhale-cli --locked

# Linux 上的 Homebrew（tap；已在 Ubuntu 上测试）
brew install Hmbown/deepseek-tui/codewhale

# 直接下载
# https://github.com/codewhale-hq/Codewhale/releases`}
        </pre>
        <p>
          输入 <code className="inline">codewhale</code> 即可启动。首次运行会自动创建 <code className="inline">~/.codewhale/</code>。
          Android arm64 / Termux 仍是预览支持：只有当所选 npm 包版本对应的 GitHub Release 发布了匹配的 Android 资产时，npm 安装才可用。
          查看 <Link href={p("/install")} className="body-link">完整安装指南</Link> 了解国内镜像、Docker 和故障排除。
        </p>
      </>
    ),
  },
  {
    q: "Codewhale 要花多少钱？",
    a: (
      <>
        智能体和终端应用免费，采用 MIT 许可证。{DESKTOP ? "桌面应用可免费下载。" : null}使用你自己的 API 密钥时，费用直接付给提供商；你自己运行的模型无需密钥。
        密钥保存在本机，除非你选择与云端计算机共享。查看页脚或输入 <code className="inline">/cost</code> 可了解当前会话的预估费用。在 0.10.6 中，运行 <code className="inline">codewhale stats</code> 可查看上下文压缩费用和工具失败记录。价格未知时会标为未知。
      </>
    ),
  },
  {
    q: "我在用 Claude Code、Cursor 或 Copilot，哪些设置可以沿用？",
    a: (
      <>
        Codewhale 会自动读取 <code className="inline">AGENTS.md</code>。为其他工具编写的指令文件，例如 <code className="inline">CLAUDE.md</code>、<code className="inline">.cursorrules</code> 或 <code className="inline">.github/copilot-instructions.md</code>，只有在你通过 <code className="inline">project_instruction_imports = [&quot;claude&quot;]</code>（或 <code className="inline">&quot;cursor&quot;</code>、<code className="inline">&quot;cline&quot;</code>、<code className="inline">&quot;windsurf&quot;</code>、<code className="inline">&quot;copilot&quot;</code>、<code className="inline">&quot;all&quot;</code>）选择启用时才会加载；发现未加载的文件时，Codewhale 会给出提示。
        <code className="inline">/import-claude</code> 会准备导入你的 Claude Code 设置和 MCP 服务器，供你审阅。<code className="inline">/plugin install</code> 接受包含技能、命令、智能体配置和 MCP 服务器的 Claude Code 插件，需要 hooks 或 LSP 服务器的插件会被拒绝。
        详见<Link href={p("/docs/claude-code")} className="body-link">从 Claude Code 迁移</Link>。
      </>
    ),
  },
  {
    q: "Codewhale 支持哪些操作系统？",
    a: (
      <>
        {DESKTOP && `桌面应用支持 macOS 13 或更高版本（Apple 芯片和 Intel）${DESKTOP_LINUX ? "，以及 Linux x64" : ""}。${DESKTOP_WINDOWS ? "桌面应用也提供适用于 x64 的 Windows 11 版本。" : "Codewhale Desktop 没有 Windows 版下载。在 Windows 上，请安装终端应用。"}`}
        {DESKTOP ? "终端应用发布的二进制文件" : "发布的二进制文件"}覆盖 x64 和 arm64 上的 Linux、macOS 和 Windows；Linux 二进制为静态链接（musl）。Android arm64 / Termux 仍为预览版。0.10.6 未在 Windows on ARM 或早期 Windows 10（1607）真机上测试。
        命令的系统沙箱在 macOS 上使用 Seatbelt，在 Linux 上安装了 bubblewrap 时使用 bubblewrap。Windows 目前没有系统沙箱，Full Access 在所有平台上都会关闭沙箱。
        各平台的安装方式见<Link href={p("/install")} className="body-link">安装指南</Link>。
      </>
    ),
  },
  {
    q: "可以在 VS Code 中使用 Codewhale 吗？",
    a: (
      <>
        可以。CodeWhale GUI（VS Code）是社区维护的图形前端，运行同一个引擎：在 VS Code 侧边栏中对话、管理线程并查看文件变更，连接你本机已在运行的 Runtime。可从 <a href="https://marketplace.visualstudio.com/items?itemName=HengQuWorld.brotherwhale-vscode" className="body-link">VS Code Marketplace</a> 安装；源码见 <a href="https://github.com/HengQuWorld/CodeWhale-VSCode" className="body-link">GitHub</a>。
      </>
    ),
  },
  {
    q: "Codewhale 和 DeepSeek TUI 是什么关系？改名是怎么回事？",
    a: (
      <>
        Codewhale 是 DeepSeek TUI 的新名称。使用 <code className="inline">codewhale</code>。如果安装方式提供了短别名，也可以用 <code className="inline">codew</code>。
        0.10.6 首次启动时会将旧文件从 <code className="inline">~/.deepseek/</code> 移到 <code className="inline">~/.codewhale/</code>，保留新目录中已有的文件。
        仍可使用 DeepSeek。输入 <code className="inline">/connect</code> 选择它。
      </>
    ),
  },
  {
    q: "如何设置 API 密钥？",
    a: (
      <>
        <pre tabIndex={0} className="code-block mb-2">
{`# 方法 1：环境变量
export DEEPSEEK_API_KEY=sk-...

# 方法 2：保存密钥（推荐 — 重启 Shell 后仍然有效）
codewhale auth set --provider deepseek     # 会提示输入密钥
# 脚本中：用 --api-key-stdin 通过管道传入

# 查看当前状态：
codewhale auth status    # 显示当前凭据来源
codewhale doctor         # 离线配置检查`}
        </pre>
        <p>
          已保存的密钥优先于提供商的默认环境变量。显式设置的 <code className="inline">api_key_env</code> 优先于密钥存储。请勿将密钥写入 Shell 历史记录。
          使用 <code className="inline">codewhale auth clear --provider deepseek</code> 移除已保存的密钥。
        </p>
        <p>
          要实际测试连接，运行 <code className="inline">codewhale doctor --probe-api</code> 检查托管提供商，或用 <code className="inline">codewhale doctor --probe-local</code> 检查本地端点。检查托管提供商可能产生费用。本地检查可能启动托管的本地服务。
        </p>
      </>
    ),
  },
  {
    q: "Codewhale 支持哪些提供商？",
    a: (
      <>
        <p className="mb-2">{ROUTES !== null ? `${RELEASE_TAG} 版本声明了 ${ROUTES} 条内置提供商路由：` : "内置提供商路由包括："}</p>
        <ul className="list-disc pl-5 space-y-1 text-sm text-ink-soft mb-3">
          <li><strong>DeepSeek</strong> — 原生 API 路由，支持推理流、缓存指标和思考力度控制。</li>
          <li><strong>Anthropic、OpenAI 和 Google</strong> — 使用你自己的 API 账号或套餐，可按会话切换。</li>
          <li><strong>任何 OpenAI 兼容端点</strong> — 网关或你自己托管的服务，通过 <code className="inline">openai</code> 提供商并设置自定义 <code className="inline">base_url</code> 接入。</li>
          <li><strong>{ROUTES !== null ? `另外 ${ROUTES - 5} 条路由` : "更多路由"}</strong>——包括 xAI、Mistral AI、Moonshot/Kimi、Z.ai、MiniMax、StepFun、Volcengine Ark、百度千帆、Model Studio、NVIDIA NIM、Fireworks、Together AI、DeepInfra、SiliconFlow、Novita、Hugging Face、OpenRouter，以及无需密钥的本地端点 SGLang、vLLM 和 Ollama。<Link href={p("/models")} className="body-link">完整列表由提供商注册表生成</Link>。</li>
        </ul>
        <p>
          设置对应的环境变量（如 <code className="inline">ANTHROPIC_API_KEY</code>）并在 <code className="inline">~/.codewhale/config.toml</code> 中配置你的提供商。
          自托管 OpenAI 兼容端点可通过 provider 配置接入。
        </p>
      </>
    ),
  },
  {
    q: "如何使用网关或自定义端点？",
    a: (
      <>
        <p className="mb-2">
          <code className="inline">ollama</code>、<code className="inline">vllm</code> 和 <code className="inline">sglang</code> 提供商已内置。其他兼容 OpenAI 的服务器，请使用 <code className="inline">openai</code> 提供商并指向你的端点。请在 <code className="inline">~/.codewhale/config.toml</code> 中把提供商和模型设置放在提供商配置表之前：
        </p>
        <pre tabIndex={0} className="code-block mb-2">
{`# ~/.codewhale/config.toml
provider = "openai"
default_text_model = "your-model-id"

[providers.openai]
api_key = "YOUR_API_KEY"
base_url = "https://your-gateway.example/v1"`}
        </pre>
        <p>
          模型 ID 以网关要求的为准。通过 <code className="inline">--provider openai</code> 或顶层 <code className="inline">provider</code> 选择路由。
        </p>
      </>
    ),
  },
  {
    q: "Plan 和 Work 两种模式有什么区别？",
    a: (
      <>
        <ul className="list-disc pl-5 space-y-2 text-sm text-ink-soft">
          <li><strong>Plan（计划）</strong>：只读调查。Codewhale 可以 grep、读文件、列目录并进行策略允许的研究，但会拒绝文件修改与 Shell 命令。</li>
          <li><strong>Work（执行）</strong>：交互式执行任务，可处理文件、运行命令并使用已连接的工具。工具是否可用以及何时请求批准，取决于当前配置和权限姿态。</li>
        </ul>
        <p className="mt-2">
          在 0.10.6 终端中按 <kbd className="font-mono text-xs px-1.5 py-0.5 hairline-t hairline-b hairline-l hairline-r">Shift+Tab</kbd> 切换权限。Ask → Accept Edits → Plan → Auto-Review → Full Access。Plan 档使用 Plan 模式，其余各档以对应权限姿态运行 Work。<kbd className="font-mono text-xs px-1.5 py-0.5 hairline-t hairline-b hairline-l hairline-r">Tab</kbd> 只补全命令、文件提及和建议，不会切换模式。Operate 已退役，<code className="inline">/mode operate</code> 会映射到 Work。
        </p>
      </>
    ),
  },
  {
    q: pickText(AUTO_ROUTING_COPY.question, "zh"),
    a: pickText(AUTO_ROUTING_COPY.answer, "zh"),
  },
  {
    q: "我的代码安全吗？Codewhale 使用什么沙箱机制？",
    a: (
      <>
        本地会话在这台电脑上运行。云端任务和共享会话会向服务发送数据。Codewhale 默认统计使用量，并在首次启动时告知你。每份报告都带有一个随机生成的安装 ID，该 ID 每 90 天更换一次，因此这些报告并不匿名。
        关闭是会被后续版本保留的选择；显示告知绝不会代你记录任何同意。开启时，会话只会把聚合的会话、功能与错误计数以及封闭枚举 POST 到 telemetry.codewhale.net 上的第一方端点，
        那是一个 Cloudflare Worker，完整源码就在仓库里。
        它的存储中没有 IP、国家或地理位置列，不记录请求日志，保留期固定为三个月。
        可选的 PostHog 转发（仅限符合条件的旧版 schema-3 和 schema-2 批次）需要运营方单独配置，并验证出口不会转发客户端 IP；其保留期由项目另行设置。源码支持不代表已启用。
        若想保持启用但不联系任何服务器，设置 <code className="inline">telemetry_endpoint = &quot;&quot;</code>。
        它永远不会携带对话、代码、prompt、文件、文件/仓库/分支名、模型内容、凭据，也不发送逐轮或逐工具时间线（见<a href="https://github.com/codewhale-hq/Codewhale/blob/main/docs/TELEMETRY.md" className="body-link">遥测 schema</a>；
        可用 <code className="inline">codewhale config set telemetry false</code> 或
        <code className="inline">CODEWHALE_TELEMETRY=0</code> 关闭）。也不要求经过托管中继。你选择的托管 provider 会收到本轮所需的
        prompt、项目上下文、工具定义与工具结果。若要让模型推理也保持本地，请使用回环地址上的本地模型路由。
        OS 命令沙箱因平台而异：macOS 在可用时使用 <strong>Seatbelt</strong>。Linux 默认在 <code className="inline">/usr/bin/bwrap</code> 已安装且探测可用时使用 <strong>bubblewrap</strong>；<code className="inline">prefer_bwrap = false</code> 退出。否则命令没有 Codewhale OS 包装器。Windows 当前报告无 OS 沙箱。
        文件工具默认只能访问工作区。扩大访问范围前请先用 <code className="inline">/trust</code> 查看当前设置。Shell 命令和 MCP 服务器另有限制。
        权限姿态可按会话配置。
      </>
    ),
  },
  {
    q: "MCP 服务器如何工作？",
    a: (
      <>
        Codewhale 是双向 MCP 客户端和服务器。在 <code className="inline">~/.codewhale/mcp.json</code> 中定义服务器。
        工具以 <code className="inline">mcp_&lt;server&gt;_&lt;tool&gt;</code> 形式呈现。你也可以通过 <code className="inline">codewhale serve --mcp</code> 将 Codewhale 暴露为 MCP 服务器。
        查看 <Link href={p("/docs/mcp")} className="body-link">文档页面</Link> 了解配置示例。
      </>
    ),
  },
  {
    q: "如何参与贡献？",
    a: (
      <>
        无需签署 CLA。提交贡献 issue，附上设计、失败的测试，或你的分支、补丁的链接；维护者会把它合入 main、运行检查，并把你署为作者或共同作者。
        维护者亲自阅读每一条内容。从标记为 <code className="inline">good first issue</code> 的议题开始。
        查看 <Link href={p("/contribute")} className="body-link">贡献页面</Link> 和 <a href="https://github.com/codewhale-hq/Codewhale/blob/main/CONTRIBUTING.md" className="body-link">CONTRIBUTING.md</a>。
      </>
    ),
  },
  {
    q: "我在国内，安装很慢怎么办？",
    a: (
      <>
        使用镜像源：
        <pre tabIndex={0} className="code-block my-2">
{`# npm 镜像
npm config set registry https://registry.npmmirror.com
npm install -g codewhale

# Cargo 镜像（清华 TUNA）
# 在 ~/.cargo/config.toml 中添加：
[source.crates-io]
replace-with = "tuna"
[source.tuna]
registry = "sparse+https://mirrors.tuna.tsinghua.edu.cn/crates.io-index/"`}
        </pre>
        <p>
          也可以从 <a href="https://github.com/codewhale-hq/Codewhale/releases" className="body-link">GitHub Releases</a> 直接下载预编译二进制。
          维护中的 CNB 镜像覆盖其文档列出的目标；Gitee 镜像只有实际存在后才会对外展示。
        </p>
      </>
    ),
  },
  {
    q: "codewhale.net 是官方网站吗？镜像站点呢？",
    a: (
      <>
        <p className="mb-2">
          <strong>codewhale.net</strong> 和 <strong>www.codewhale.net</strong> 是
          Codewhale 的官方站点，部署在 Cloudflare 上。网站源码存放于{" "}
          <code className="inline">codewhale-hq/Codewhale</code> 仓库的{" "}
          <code className="inline">web/</code> 目录下，任何人都可自行部署为镜像。
        </p>
        <p className="mb-2">
          所有正式发布和 SHA-256 校验文件仅通过{" "}
          <a href="https://github.com/codewhale-hq/Codewhale/releases" className="body-link">GitHub Releases</a> 分发。
          npm 包从 GitHub Releases 下载经校验的二进制。
        </p>
        <p className="mb-2">
          面向无法稳定访问 GitHub 的用户，提供 CNB 镜像（
          <Link href={p("/install")} className="body-link">docs/CNB_MIRROR.md</Link>）。
          Cargo 用户可使用 TUNA 镜像在国内加速下载。
        </p>
        <p>
          自行部署的网站副本、镜像站和第三方包不受 Codewhale 项目控制。
          请验证下载来源和校验和。
        </p>
      </>
    ),
  },
  {
    q: "为什么 token 消耗这么大？/ 缓存命中率为什么低？",
    a: pickText(AUTO_ROUTING_COPY.cache, "zh"),
  },
  {
    q: "如何更新 Codewhale？",
    a: (
      <>
        <pre tabIndex={0} className="code-block mb-2">
{`# 安装器或发布二进制安装
codewhale update --check
codewhale update
codewhale --version

# npm（codewhale update 不会更新 npm 安装）
npm install -g codewhale@latest

# Cargo
cargo install codewhale-cli --locked --force

# Homebrew tap
brew update && brew upgrade codewhale`}
        </pre>
        <p>
          如果通过包管理器安装，请用原包管理器更新，再运行 <code className="inline">codewhale --version</code> 确认版本。
          如果镜像延迟，请从 <a href="https://github.com/codewhale-hq/Codewhale/releases" className="body-link">GitHub Releases</a> 直接下载。
        </p>
      </>
    ),
  },
];

