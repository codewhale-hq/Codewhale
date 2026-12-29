<!-- source: README.md sha256:bbc1cf12d5f2 -->
<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="../../brand/wordmark-inverted.svg">
  <img src="../../brand/wordmark.svg" alt="Codewhale" width="320">
</picture>

**Codewhale は Rust で書かれたオープンソースのコーディングエージェントで、デスクトップアプリでもターミナルでも使えます。ホスト型またはローカルのモデルを選び、複数のエージェントに作業を分担させて結果を確認できます。**

[デスクトップアプリ](https://codewhale.net/install#desktop) を macOS（Apple silicon または Intel）または Linux x64 向けにダウンロードするか、次のコマンドで macOS または Linux にターミナルアプリをインストールしてください（Windows x64 では winget を使います。[インストール](#インストール)を参照）：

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

[ウェブサイト](https://codewhale.net) · [ドキュメント](../README.md) · [変更履歴](../../CHANGELOG.md) · [コントリビュート](../../CONTRIBUTING.md)

[English](../../README.md) · [简体中文](README.zh-CN.md) · [Tiếng Việt](README.vi.md) · [Bahasa Indonesia](README.id.md) · [한국어](README.ko-KR.md) · [Español](README.es-419.md) · [Português](README.pt-BR.md) · [Русский](README.ru.md) · [Українська](README.uk.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [繁體中文](README.zh-TW.md) · [हिन्दी](README.hi.md) · [Türkçe](README.tr.md) · [Italiano](README.it.md) · [Polski](README.pl.md) · [العربية](README.ar.md) · [Català](README.ca.md)

<sub>この翻訳は機械翻訳による下書きで、ネイティブによるレビューはまだありません。</sub>

<img src="../../web/public/codewhale-tui-latest.png" width="760" alt="StepFun (step-5) で実際のタスクを完了したターミナルの Codewhale v0.10.5：ls.py を編集し、python3 -m unittest -v test_ls.py の実行前に承認を待ち、2 件のテストに合格して結果を報告しています。">

<sub>公開版 Codewhale v0.10.5 (fbfb04730783) で StepFun の step-5 を Accept Edits モードで実行した実際のセッション。</sub>

</div>

## ターミナル版 0.10.6 の新機能

- **オフラインでモデルを検索** — `codewhale models --search "hy4.1 flash"`
- **会話とワーカーを表示** — `F6` · `/view`
- **ワーカーのモデルをロールに保存** — `/fleet workers` → `S`
- **圧縮コストとツールの失敗を確認** — `codewhale stats`
- **Computer Use をオン・オフにする** — `/plugin` → **Computer Use**
- **ChatGPT アカウントを切り替える** — `/connect openai-codex`

[更新手順と既知の問題](../../CHANGELOG.md#0106---2026-12-28) · `/change`

## インストール

### デスクトップアプリ

Codewhale Desktop は、macOS（Apple silicon または Intel）向けには署名・公証済みのディスクイメージとして、Linux x64 向けには apt パッケージまたは AppImage として提供されます。[codewhale.net/install](https://codewhale.net/install#desktop) からダウンロードしてください。独自のエンジンを内蔵しているためターミナルアプリは不要で、ターミナルに `codewhale` コマンドも追加しません。Codewhale Desktop には Windows 版のダウンロードはありません。Windows ではターミナルアプリをインストールしてください。

### ターミナルアプリ

上のインストールスクリプトは、macOS と Linux でチェックサム検証済みの `codewhale` と短縮エイリアス `codew` を `~/.local/bin` に配置します。シェルで `command not found` と表示される場合は、`~/.local/bin` を `PATH` に追加してください（[詳細](../INSTALL.md#put-it-on-your-path)）。直接インストールした場合は `codewhale update --check` で更新を確認し、`codewhale update` で適用します。パッケージマネージャーを使った場合は同じツールで更新してください。

```bash
winget install --id HunterBown.CodeWhale --exact --source winget  # Windows x64
npm install -g codewhale                                          # wraps the same release binaries
cargo install codewhale-cli --locked                              # builds from source; can trail GitHub Releases
```

ビルド済みバイナリは Linux、macOS、Windows（x64・arm64）向けに提供されます。
**0.10.6 は Windows on ARM と初期の Windows 10（バージョン 1607）での実機テストを行っていません。** Windows ARM64 では ARM64 ネイティブ版 Node.js と npm を使ってください。
Scoop、Nix、Linux 版 Homebrew、Android/Termux（プレビュー）、手動ダウンロードは [docs/INSTALL.md](../INSTALL.md)、コンテナイメージは [docs/DOCKER.md](../DOCKER.md) を参照してください。`PATH` 上で別バージョンのバイナリが競合しないよう、1 台につき 1 つのインストール方法のみを使用してください。

## クイックスタート

デスクトップアプリでは、作業するフォルダーを選び、そのフォルダー内のファイルを扱ってよいか Codewhale に尋ねられたら Trust folder を選び、モデルプロバイダーを API キーで接続するか、コンピューター上で Ollama を実行中なら Ollama を選んでから、メッセージボックスにタスクを入力します（[各手順](../INSTALL.md#desktop-app-first-run)）。

ターミナルでは：

1. 作業内容をコミットまたはスタッシュし、git リポジトリのルートで `codewhale` を起動します。
2. 0.10.6 のターミナルでは `/connect` で最初のプロバイダーまたはローカルモデルを選びます。プロバイダーの変更は `/provider` または `F3`、モデルの変更は `/model` です。既存の Codewhale アカウントには `codewhale login` または `/login` でログインできます。
3. タスクを入力します：

```text
Fix the failing tests and explain what changed.
```

承認を求められたら操作内容を確認してください。`d` で詳細を表示し、`y` で今回のみ許可、`n` で拒否します。0.10.6 では `a` でこの会話中の許可を選び、`Enter` で確定するか `Esc` で戻ります。`F6` または `/view` で Agent View を開くと、応答を待っている会話やワーカーを確認できます。他のコマンドとキー操作は `/help` を参照してください。

## 主な機能

- **プロバイダーとローカルモデル。** Anthropic、OpenAI、DeepSeek（デフォルトは `deepseek-flash` / V4.1 Flash、[詳細](../PROVIDERS.md#deepseek-v41-flash)）、Google、Mistral、Moonshot、OpenRouter、xAI、OpenAI 互換エンドポイント、Ollama・vLLM・SGLang などのローカルランタイムに対応。`/router` で `/model auto` のルーティングを設定し、`/turn inspect` で遅延とコストを確認できます。詳しくは[プロバイダー](../PROVIDERS.md) を参照してください。
- **レシートとロールバック：** `/receipts`（終了後は `codewhale receipts --last`）で、変更ファイル、実行コマンド、Web/MCP 呼び出し、サブエージェント、承認履歴、失敗を記録します。`/undo` は復元ポイントを確認し、その後の編集が上書きされる場合は中止します。`/undo select` で戻る位置を選べます。`/restore` はその後の編集を上書きすることがあり、`/trust on` または Full Access が必要です。詳しくは[レシート](../RECEIPTS.md) を参照してください。
- **サブエージェント、Fleet、ワークフロー：** `/goal` で複数ターンにわたる目標を保持し、[サブエージェント](../SUBAGENTS.md) への委任、役割とモデルを分けた [Fleet](../FLEET.md) の協調実行、リポジトリ管理の [ワークフロー](../WORKFLOW_AUTHORING.md) 実行が行えます。Full Access でも、エージェントが提案する継続的な目標は一つずつ確認が必要です。
- **MCP、スキル、フック、プラグイン：** [MCP サーバー](../MCP.md)、[スキル](../SKILLS.md)、[プラグイン](../PLUGINS.md)、ライフサイクル [フック](../HOOKS.md) を接続できます。既定では、`tool_search` が必要に応じて MCP ツールのスキーマを読み込み、ツールを直接呼び出せるようにします。`execute_tools` を使うと、同じ承認ルールで複数の呼び出しをまとめて実行できます。[Computer Use](https://github.com/codewhale-hq/codewhale-cu-plugin)（macOS と Windows x64 向けプレビュー）は、内容を確認して有効にするまでオフです。 `/plugin` を開くと、最新安定版のインストール、アクセス権の確認、オンとオフの切り替えができます。 [設定とアップデート](../PLUGIN_MARKETPLACE.md#computer-use-across-versions)
- **既存ツールとの互換性：** `AGENTS.md` を自動で読み込みます。`CLAUDE.md`、`.cursorrules`、`.github/copilot-instructions.md` は [config.example.toml](../../config.example.toml) の `project_instruction_imports` で明示的に有効化できます。`/import-claude` で Claude Code の設定と MCP サーバーを取り込み、`/plugin install` で Claude Code プラグイン（スキル、コマンド、エージェントプロファイル、MCP）および DeepSeek Harness (DSH) プラグインを導入できます（[詳細](../CLAUDE_PLUGIN_COMPAT.md)）。

## 起動方法

| コマンド | 用途 |
| --- | --- |
| `codewhale` | 対話型ターミナルアプリ |
| `codewhale exec "…"` | スクリプトや CI 向けのヘッドレス単発実行（[ガイド](../INSTALL.md#headless-scripts-ci)；サンドボックス未指定の `--auto` は Full Access で動作） |
| `codewhale web` | `127.0.0.1` で動作するローカル Web クライアント（[ガイド](../WEB.md)） |
| `codewhale review --pr N` | GitHub PR のアドバイザリーレビュー；[GitHub Bot セットアップ](../GITHUB_ACTION.md#set-up-your-own-bot) で自分のキーを使って実行 |
| `codewhale app-server --http` | スレッド、イベント、承認、ターンごとの差分を扱うローカル HTTP [Runtime API](../RUNTIME_API.md) |
| `codewhale serve --acp` | Zed などのエディタ向けに stdio で提供する Agent Client Protocol |

すべての入口は単一の Rust エンジンを共有しています（[アーキテクチャ](../ARCHITECTURE.md)）。コミュニティ保守の [VS Code 拡張機能](https://marketplace.visualstudio.com/items?itemName=HengQuWorld.brotherwhale-vscode)（[ソース](https://github.com/HengQuWorld/CodeWhale-VSCode)）も同じエンジンに接続します。現在のリリース状況やデスクトップ・クラウドの進捗は [最新リリースノート](https://github.com/codewhale-hq/Codewhale/releases/latest) と [ロードマップ](../ROADMAP.md) を参照してください。

## 権限、サンドボックス、プライバシー

`Shift+Tab` で権限モードを切り替えます：**Ask → Accept Edits → Plan → Auto-Review → Full Access**（`Tab` は補完のみ）。**Accept Edits**（デフォルト）は git リポジトリ内のファイル編集を自動適用し、コマンド実行前に確認します。**Ask** はファイル編集やシェルコマンドの実行前に確認します。**Plan** は読み取り専用です。**Auto-Review** はルールとレビューモデルで通常の呼び出しを許可し、高リスクな操作を拒否します。**Full Access** は通常のツール承認を省略し、OS のサンドボックスを無効にします。リポジトリの規則と管理ポリシーは引き続き適用されます。詳しくは[モード](../MODES.md) を参照してください。

Ask、Accept Edits、Auto-Review では、対応 OS のサンドボックス内でコマンドを実行します（macOS は Seatbelt、Linux は bubblewrap、Windows は OS サンドボックス未対応）。サンドボックス内のコマンドとターミナルセッションは、`~/.ssh`、`~/.aws`、`.env` などの認証情報パスを読み取れません。`/preview-request` を使うと、送信前にマスク済みのリクエスト内容を確認できます。

プロバイダーのキーはローカルに保存されます。クラウドセッションと共有するキーは自分で選べます。ログインだけでは共有されません。ローカルモデルにキーは不要です。料金が分かる場合は `/cost` とフッターにセッションの費用が表示されます。

集計テレメトリはデフォルトで有効です（バージョン、OS、セッション長と結果、内蔵プロバイダー ID、内蔵公開カタログのモデル ID（カスタム・プライベート・ローカルモデルは `other` に分類）、トークン合計、内蔵ツールの呼び出し・エラー回数、機能・エラー回数；90 日ごとにローテーションするランダムなインストール ID；コード・プロンプト・会話・カスタム／プライベートモデル名・ファイル／リポジトリ／ブランチ名・認証情報・IP アドレスは一切送信しません）。送信待ちのレポートは `codewhale config telemetry --show-pending` で確認できます。無効にするには次のコマンドを実行してください。

```bash
codewhale config set telemetry false
```

起動時には GitHub の新リリース確認（`CODEWHALE_NO_UPDATE_CHECK=1` でスキップ）と、約 1 時間ごとの新しいモデルの確認も行います。確認先は `codewhale.net` で、応答できない場合は `models.dev` です（`CODEWHALE_DISABLE_MODELS_DEV_FETCH=1` または `[catalog] auto_refresh = false` でスキップ、CI 環境と `DO_NOT_TRACK` では自動抑止）。詳細は [認可順序](../AUTHORIZATION_ORDER.md)、[サンドボックス](../SANDBOX.md)、[テレメトリ](../TELEMETRY.md) を参照してください。

## ドキュメント

このガイドは 0.10.6 のソースに基づいています。`codewhale --version` の結果を[最新の公開版](https://github.com/codewhale-hq/Codewhale/releases/latest)と照らし合わせてください。

| はじめに | リファレンス |
| --- | --- |
| [ユーザーガイド](../GUIDE.md) | [設定](../CONFIGURATION.md) |
| [インストール](../INSTALL.md) | [アーキテクチャ](../ARCHITECTURE.md) |
| [プロバイダーとローカルモデル](../PROVIDERS.md) | [Runtime API](../RUNTIME_API.md) |
| [モードと権限](../MODES.md) | [プラグイン開発](../PLUGIN_AUTHORING.md) |
| [キーバインド](../KEYBINDINGS.md) | [レシート](../RECEIPTS.md) |
| [GitHub PR レビュー](../GITHUB_ACTION.md) | [全ドキュメント](../README.md) |

## コントリビュートとライセンス

<a href="../CONTRIBUTORS.md#everyone"><img src="../assets/contributors.png" width="760" alt="Codewhale コントリビューター一覧"></a>

[コントリビューター一覧](../CONTRIBUTORS.md)（`scripts/release/contributor-wall.py`）には、コード提供、共同コミット、引き継ぎ PR、報告者が記録されます。バグ報告や機能提案は [Issues](https://github.com/codewhale-hq/Codewhale/issues/new/choose)、質問は [Discussions](https://github.com/codewhale-hq/Codewhale/discussions)、コントリビューションガイドラインと構成は [CONTRIBUTING.md](../../CONTRIBUTING.md)（[プロジェクト構成](../../CONTRIBUTING.md#project-structure)）をご覧ください。[Discord](https://discord.gg/37gfS3ksug) に参加するか、WeChat で `hunterbown` を追加して Whale Brothers グループへどうぞ。

Codewhale は `deepseek-tui` から派生しており、その設定とセッションとの後方互換性を維持しています。独立して保守されており、DeepSeek やその他のモデルプロバイダーとは提携していません。

[MIT](../../LICENSE) ライセンスです。サードパーティ表記は [同梱ソース](../../THIRD_PARTY_NOTICES.md) および [参考設計](../THIRD_PARTY_NOTICES.md) に記載しています。
