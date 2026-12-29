<!-- source: README.md sha256:bbc1cf12d5f2 -->
<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../brand/wordmark-inverted.svg">
  <img src="../../brand/wordmark.svg" alt="Codewhale" width="320">
</picture>

**Codewhale 是以 Rust 撰寫的開源程式設計代理，可在桌面應用程式或終端機中使用。你可以選擇託管或本機模型，將任務分給多個代理，再檢查結果。**

可下載適用於 macOS（Apple silicon 或 Intel）或 Linux x64 的[桌面應用程式](https://codewhale.net/install#desktop)，或以下列指令在 macOS 或 Linux 上安裝終端機應用程式（Windows x64 請使用 winget，參見[安裝](#安裝)）：

```bash
curl -fsSL https://codewhale.net/install.sh | sh
```

[![Latest release](https://img.shields.io/github/v/release/codewhale-hq/Codewhale?label=release)](https://github.com/codewhale-hq/Codewhale/releases/latest)
[![CI](https://github.com/codewhale-hq/Codewhale/actions/workflows/ci.yml/badge.svg)](https://github.com/codewhale-hq/Codewhale/actions/workflows/ci.yml)
[![Built With Ratatui](https://ratatui.rs/built-with-ratatui/badge.svg)](https://ratatui.rs/)
[![crates.io](https://img.shields.io/crates/v/codewhale-cli?label=crates.io)](https://crates.io/crates/codewhale-cli)
[![npm](https://img.shields.io/npm/v/codewhale?label=npm)](https://www.npmjs.com/package/codewhale)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](../../LICENSE)
[![Discord](https://img.shields.io/badge/Discord-join-5865F2?logo=discord&logoColor=white)](https://discord.gg/37gfS3ksug)

[網站](https://codewhale.net) · [文件](../README.md) · [更新紀錄](../../CHANGELOG.md) · [參與貢獻](../../CONTRIBUTING.md)

[English](../../README.md) · [简体中文](README.zh-CN.md) · [日本語](README.ja-JP.md) · [Tiếng Việt](README.vi.md) · [Bahasa Indonesia](README.id.md) · [한국어](README.ko-KR.md) · [Español](README.es-419.md) · [Português](README.pt-BR.md) · [Русский](README.ru.md) · [Українська](README.uk.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [हिन्दी](README.hi.md) · [Türkçe](README.tr.md) · [Italiano](README.it.md) · [Polski](README.pl.md) · [العربية](README.ar.md) · [Català](README.ca.md)

<sub>本翻譯為機器草稿，尚未經母語者審校。</sub>

<img src="../../web/public/codewhale-tui-latest.png" width="760" alt="Codewhale v0.10.5 在終端機中以 StepFun (step-5) 完成真實任務後的畫面：它編輯了 ls.py，在執行 python3 -m unittest -v test_ls.py 前等待核准，2 項測試全部通過並回報結果。">

<sub>在已發布的 Codewhale v0.10.5 (fbfb04730783) 上使用 StepFun 的 step-5 以 Accept Edits 模式執行的真實工作階段。</sub>

</div>

## 終端機版 0.10.6 的新功能

- **離線搜尋模型** — `codewhale models --search "hy4.1 flash"`
- **查看對話和工作代理程式** — `F6` · `/view`
- **將工作代理程式的模型儲存至角色** — `/fleet workers` → `S`
- **查看上下文壓縮費用與工具失敗紀錄** — `codewhale stats`
- **開啟或關閉 Computer Use** — `/plugin` → **Computer Use**
- **切換 ChatGPT 帳號** — `/connect openai-codex`

[升級說明和已知問題](../../CHANGELOG.md#0106---2026-12-28) · `/change`

## 安裝

### 桌面應用程式

Codewhale Desktop 在 macOS（Apple silicon 或 Intel）上以經過簽署與公證的磁碟映像檔提供，在 Linux x64 上以 apt 套件或 AppImage 提供。請從 [codewhale.net/install](https://codewhale.net/install#desktop) 下載。它內含自己的引擎，因此不需要終端機應用程式，也不會在終端機中新增 `codewhale` 指令。Codewhale Desktop 沒有 Windows 版下載。在 Windows 上，請安裝終端機應用程式。

### 終端機應用程式

上方安裝腳本會在 macOS 與 Linux 上將經過校驗碼驗證的 `codewhale` 及其短別名 `codew` 安裝至 `~/.local/bin`。若終端機顯示 `command not found`，請將 `~/.local/bin` 加入 `PATH`（[詳情](../INSTALL.md#put-it-on-your-path)）。直接安裝時，可用 `codewhale update --check` 檢查更新，再用 `codewhale update` 安裝更新。透過套件管理員安裝時，請用原本的套件管理員更新。

```bash
winget install --id HunterBown.CodeWhale --exact --source winget  # Windows x64
npm install -g codewhale                                          # wraps the same release binaries
cargo install codewhale-cli --locked                              # builds from source; can trail GitHub Releases
```

預編譯執行檔涵蓋 Linux、macOS 與 Windows（x64 與 arm64）。
**0.10.6 尚未在搭載 Windows on ARM 或早期 Windows 10（1607 版）的實體裝置上測試。** 在 Windows ARM64 上，請使用原生 ARM64 版 Node.js 和 npm 安裝。
Scoop、Nix、Linux Homebrew、Android/Termux（預覽版）與手動下載方式請見 [docs/INSTALL.md](../INSTALL.md)，容器映像請見 [docs/DOCKER.md](../DOCKER.md)。每台機器請僅使用一種安裝方式，避免 `PATH` 上出現彼此遮蔽的執行檔。

## 快速開始

在桌面應用程式中，選擇要工作的資料夾；當 Codewhale 詢問能否使用該資料夾中的檔案時，選擇 Trust folder；以 API 金鑰連接一個模型供應商，或在本機執行 Ollama 時選擇 Ollama；接著在訊息框中輸入任務（[詳細步驟](../INSTALL.md#desktop-app-first-run)）。

在終端機中：

1. 先提交或暫存目前修改，接著在 git 儲存庫根目錄執行 `codewhale`。
2. 在 0.10.6 終端機中，請用 `/connect` 自行選擇第一個供應商或本機模型。用 `/provider` 或 `F3` 更換供應商，用 `/model` 切換模型。已有 Codewhale 帳號的使用者可用 `codewhale login` 或 `/login` 登入。
3. 輸入任務：

```text
Fix the failing tests and explain what changed.
```

收到核准要求時，先看清楚操作內容。按 `d` 查看詳細資料，按 `y` 僅允許這一次，按 `n` 拒絕。在 0.10.6 中，按 `a` 選取「在這次對話中允許」，再按 `Enter` 確認或 `Esc` 返回。用 `F6` 或 `/view` 開啟代理檢視，查看哪些對話和工作代理在等你回覆。其他指令和快速鍵見 `/help`。

## 核心能力

- **供應商與本機模型。** 支援 Anthropic、OpenAI、DeepSeek（選取後預設 `deepseek-flash` / V4.1 Flash，[詳情](../PROVIDERS.md#deepseek-v41-flash)）、Google、Mistral、Moonshot、OpenRouter、xAI、OpenAI 相容端點，以及 Ollama、vLLM 或 SGLang 等本機執行環境。用 `/router` 設定 `/model auto` 的路由，用 `/turn inspect` 查看延遲與費用。詳見[供應商文件](../PROVIDERS.md)。
- **收據與復原：** `/receipts`（或離開後執行 `codewhale receipts --last`）記錄修改的檔案、執行的指令、Web/MCP 呼叫、子代理、核准紀錄與失敗項目。`/undo` 會檢查還原點，拒絕覆寫後續修改。用 `/undo select` 選擇還原位置。`/restore` 可能覆寫後續修改，需要 `/trust on` 或 Full Access。詳見[收據文件](../RECEIPTS.md)。
- **子代理、編隊與工作流：** 以 `/goal` 跨輪次維持目標，將工作委派給 [子代理](../SUBAGENTS.md)，協調依角色與模型分工的 [Fleet 編隊](../FLEET.md)，或執行儲存庫內建的 [工作流](../WORKFLOW_AUTHORING.md)。即使使用 Full Access，代理提出的每個長期目標仍須由你確認。
- **MCP、技能、掛鉤與外掛：** 連接 [MCP 伺服器](../MCP.md)，載入 [技能](../SKILLS.md)、[外掛](../PLUGINS.md) 與生命週期 [掛鉤](../HOOKS.md)。預設由 `tool_search` 按需載入 MCP 工具的參數定義，載入後即可直接呼叫。也可使用 `execute_tools` 批次呼叫，適用相同的核准規則。[Computer Use](https://github.com/codewhale-hq/codewhale-cu-plugin)（macOS 和 Windows x64 預覽版）預設關閉，需經你審查後手動啟用。 開啟 `/plugin` 即可安裝最新穩定版、審核存取權限並開啟或關閉外掛。 [設定與更新](../PLUGIN_MARKETPLACE.md#computer-use-across-versions)
- **無縫相容：** 自動讀取 `AGENTS.md`。如需載入 `CLAUDE.md`、`.cursorrules` 或 `.github/copilot-instructions.md`，可在 [config.example.toml](../../config.example.toml) 中設定 `project_instruction_imports`。透過 `/import-claude` 匯入 Claude Code 設定與 MCP 伺服器，或使用 `/plugin install` 安裝 Claude Code 外掛（技能、指令、代理設定檔、MCP）與 DeepSeek Harness (DSH) 外掛（[詳情](../CLAUDE_PLUGIN_COMPAT.md)）。

## 執行入口

| 指令 | 用途 |
| --- | --- |
| `codewhale` | 互動式終端機應用程式 |
| `codewhale exec "…"` | 適合腳本與 CI 的無介面單任務執行器（[指南](../INSTALL.md#headless-scripts-ci)；未啟用沙盒時 `--auto` 使用 Full Access） |
| `codewhale web` | 執行於 `127.0.0.1` 的本機 Web 用戶端（[指南](../WEB.md)） |
| `codewhale review --pr N` | 建議性 GitHub PR 審查；[GitHub 機器人設定](../GITHUB_ACTION.md#set-up-your-own-bot) 使用你自己的金鑰執行 |
| `codewhale app-server --http` | 本機 HTTP [Runtime API](../RUNTIME_API.md)，提供執行緒、事件、核准與每輪 diff |
| `codewhale serve --acp` | 透過 stdio 提供 Agent Client Protocol，支援 Zed 等編輯器 |

所有入口共用同一個 Rust 引擎（[架構說明](../ARCHITECTURE.md)）。社群維護的 [VS Code 擴充功能](https://marketplace.visualstudio.com/items?itemName=HengQuWorld.brotherwhale-vscode)（[原始碼](https://github.com/HengQuWorld/CodeWhale-VSCode)）同樣連線至此引擎。最新發行與桌面端／雲端進度請見 [最新發行說明](https://github.com/codewhale-hq/Codewhale/releases/latest) 與 [路線圖](../ROADMAP.md)。

## 權限、沙盒與隱私

按 `Shift+Tab` 切換權限模式：**Ask → Accept Edits → Plan → Auto-Review → Full Access**（`Tab` 僅用於自動補全）。**Accept Edits**（預設）直接套用 git 儲存庫內的檔案編輯，並在執行指令前詢問。**Ask** 於編輯或執行 shell 指令前詢問。**Plan** 為唯讀模式。**Auto-Review** 透過規則與審查模型核准例行呼叫並阻擋高風險操作。**Full Access** 略過例行工具核准並停用作業系統沙箱。儲存庫規則和受管原則仍適用。詳見[權限模式](../MODES.md)。

在 Ask、Accept Edits 與 Auto-Review 模式下，指令會在可用的作業系統沙盒內執行：macOS 使用 Seatbelt，Linux 使用 bubblewrap（Windows 尚無 OS 沙盒）。沙盒內的指令與終端機工作階段無法讀取 `~/.ssh`、`~/.aws` 或 `.env` 等憑證路徑。執行 `/preview-request` 可在送出前檢視去識別化的請求預覽。

供應商金鑰儲存在本機。你可以選擇與雲端工作階段共用哪些金鑰，光是登入不會共用金鑰。本機模型不需要金鑰。價格已知時，`/cost` 和頁尾會顯示工作階段費用。

彙總遙測預設啟用（版本、作業系統、工作階段長度與結果、內建供應商 ID、內建公開目錄中的模型 ID（自訂、私有或本機模型記為 `other`）、彙總 token 數量、內建工具呼叫與錯誤計數、功能與錯誤計數；每 90 天輪換的隨機安裝 ID；絕不上傳程式碼、提示詞、對話內容、自訂/私有模型名稱、檔案/儲存庫/分支名稱、憑證或 IP 位址）。用 `codewhale config telemetry --show-pending` 查看待傳送的報告。執行下列指令可關閉使用統計。

```bash
codewhale config set telemetry false
```

啟動時 Codewhale 也會檢查 GitHub 是否有新版本（設定 `CODEWHALE_NO_UPDATE_CHECK=1` 可略過），並大約每小時在 `codewhale.net` 上檢查一次新模型，它無法回應時改用 `models.dev`（設定 `CODEWHALE_DISABLE_MODELS_DEV_FETCH=1` 或 `[catalog] auto_refresh = false` 可略過；在 CI 環境與 `DO_NOT_TRACK` 下自動停用）。詳見 [授權順序](../AUTHORIZATION_ORDER.md)、[沙盒機制](../SANDBOX.md) 與 [遙測說明](../TELEMETRY.md)。

## 文件

這些指南依據 0.10.6 的原始碼撰寫。請執行 `codewhale --version` 並與[最新發布版本](https://github.com/codewhale-hq/Codewhale/releases/latest)核對。

| 快速入門 | 參考文件 |
| --- | --- |
| [使用者指南](../GUIDE.md) | [設定說明](../CONFIGURATION.md) |
| [安裝指南](../INSTALL.md) | [架構設計](../ARCHITECTURE.md) |
| [供應商與本機模型](../PROVIDERS.md) | [Runtime API](../RUNTIME_API.md) |
| [模式與權限](../MODES.md) | [外掛開發](../PLUGIN_AUTHORING.md) |
| [快捷鍵](../KEYBINDINGS.md) | [收據說明](../RECEIPTS.md) |
| [GitHub PR 審查](../GITHUB_ACTION.md) | [所有文件](../README.md) |

## 貢獻與授權條款

<a href="../CONTRIBUTORS.md#everyone"><img src="../assets/contributors.png" width="760" alt="Codewhale 貢獻者牆"></a>

[貢獻者牆](../CONTRIBUTORS.md)（`scripts/release/contributor-wall.py`）記錄所有程式碼提交、共同作者、延續併入的 PR 與署名回報。錯誤回報與功能建議請至 [Issues](https://github.com/codewhale-hq/Codewhale/issues/new/choose)，問題討論請至 [Discussions](https://github.com/codewhale-hq/Codewhale/discussions)，貢獻規範與目錄架構請見 [CONTRIBUTING.md](../../CONTRIBUTING.md)（[專案結構](../../CONTRIBUTING.md#project-structure)）。歡迎加入 [Discord](https://discord.gg/37gfS3ksug)，或在 WeChat 加入 `hunterbown` 申請加入 Whale Brothers 群組。

Codewhale 源自 `deepseek-tui`，並維持對其設定與工作階段的向下相容。本專案由社群獨立維護，與 DeepSeek 或任何其他模型供應商無隸屬關係。

採用 [MIT](../../LICENSE) 授權條款。第三方聲明請見 [內嵌原始碼聲明](../../THIRD_PARTY_NOTICES.md) 與 [改編設計聲明](../THIRD_PARTY_NOTICES.md)。
