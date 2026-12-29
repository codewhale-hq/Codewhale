import type { ComputerUseDict } from "../types";

/**
 * Japanese dictionary for `app/[locale]/computer-use/page.tsx` and the
 * Computer Use section of the install page. Product names, the menu items
 * Pause, Stop and Check for updates, and the macOS setting names stay as the
 * app shows them; the macOS setting and folder names use the labels of the
 * Japanese system UI (アクセシビリティ / 画面収録 / アプリケーション).
 */
export const computerUse: ComputerUseDict = {
  metaTitle: "Computer Use · プレビュー · Codewhale",
  metaDescription: "エージェントに macOS と Windows のアプリでの作業を任せられます。Mac では、エージェントの作業中もコンピューターを使い続けられます。Computer Use ヘルパーをダウンロードできます。",
  title: "Computer Use",
  lead: "エージェントに macOS と Windows のアプリでの作業を任せられます。Mac では、エージェントの作業中もコンピューターを使い続けられます。",
  publisher: "Codewhale 提供",
  download: "Mac 版をダウンロード",
  downloadZip: "ZIP アーカイブ（アプリ内アップデーターが使用）",
  downloadWindows: "Windows 版をダウンロード（x64 プレビュー）",
  windowsReceipt: "Windows SHA-256 チェックサム",
  requirements: "macOS 13.5 以降（Apple シリコン・Intel）· Windows 11 x64 プレビュー",
  included: "ダウンロードするのはアプリひとつだけ。Node やコンパイラーを別途インストールする必要はありません。",
  pendingTitle: "Mac 版ダウンロードを準備中",
  pendingBody: "Apple の公証とリリース前チェックが完了し次第、公開インストーラーをここで提供します。",
  unavailableTitle: "ダウンロードの提供状況を確認できませんでした",
  unavailableBody: "ページを再読み込みして再試行するか、下の公開済みリリースをご確認ください。",
  releases: "公開済みリリース",
  receipt: "ダウンロードの検証情報",
  whatsNewTitle: "{version} の新機能",
  whatsNewScope: "macOS ベータ版、未署名の Windows x64 プレビュー版、Linux 実験版の主な変更点です。",
  whatsNewItems: [
    { title: "入力先を事前に確認", body: "入力先を特定のフィールドや表計算のセルに限定できます。エージェントは入力先を確認できない場合、入力前に停止します。" },
    { title: "起動時にアプリの状態を確認", body: "アプリを開くときに、スクリーンショットとアクセシビリティツリーをまとめて取得できます。" },
    { title: "Mac の権限を確認", body: "画面収録の権限を調べる際に、スクリーンショットを撮らなくなりました。macOS が時間内に応答しない場合、権限は「不明」と表示されます。" },
    { title: "Windows でバックグラウンド操作", body: "Computer Use はまずアクセシビリティ機能での操作を試みます。一部の操作には引き続き実際のマウスやキーボードを使います。" },
    { title: "Linux で表計算シートを読み取る", body: "表示中のセルの値、選択範囲、テキストの書式を読み取れます。" },
  ],
  whatsNewLimits: "一括操作の制限時間は全ステップで共通です。時間切れになった場合は、どこまで実行されたかを確認してから再試行してください。",
  setup: "Computer Use をセットアップする",
  steps: [
    { title: "アプリをインストールする", body: "ディスクイメージを開き、Codewhale Computer Use を「アプリケーション」フォルダにドラッグします。「アプリケーション」から起動し、メニューバーのクジラのアイコンから Computer Use を選択してください。Windows では ZIP を展開し、Codewhale Computer Use.exe を起動します。" },
    { title: "権限を確認する", body: "セットアップのボタンから、システム設定の「アクセシビリティ」と「画面収録」を開きます。どの権限を許可するかはあなたが決めます。Windows では追加の権限は必要ありません。" },
    { title: "エージェントを接続する", body: "Codewhale のターミナルで /plugin を開き、Computer Use をオンにします（Node.js 20 以降が必要です）。初回はダウンロードの検証後にアクセス権を確認します。スイッチがない場合は、下記の MCP 直接接続を使ってください。" },
  ],
  controlsTitle: "いつでも操作を管理",
  controlsBody: "macOS の権限を許可すると、標準モードではアプリごとの確認なしで動作します。拒否したアプリにはアクセスできません。Pause は操作を一時停止し、Stop computer use は現在のセッションを終了します。厳格な承認モードも選べます。作業を見たいときはライブプレビューを依頼してください。",
  updateTitle: "アップデートはあなたのタイミングで",
  updateBody: "アプリから Check for updates（アップデートを確認）を選択します。インストール前にダウンロードしたファイル、Codewhale の署名、Apple の公証を検証し、復旧用に以前のアプリを保持します。Windows では最新の ZIP をダウンロードし、SHA-256 チェックサムを確認します。",
  help: "セットアップとトラブルシューティング",
  notes: "リリースノート",
  demo: "バックグラウンドチェックを見る",
  source: "GitHub で見る",
  platforms: "macOS アプリは公証済みです。Windows 11 x64 プレビューは署名されていません。Linux は実験的で、ソースまたは Docker から利用します。Windows と Linux では、エージェントが一部の操作で、あなたの実際のマウスとキーボードを使います。",
  connectTitle: "MCP で直接接続する",
  connectVersion: "Codewhale 0.10.2 には旧版の Computer Use プラグインが内蔵されています。カタログからインストールしても更新されません。インストール済みの Mac ヘルパーに MCP で直接接続してください。",
  connectLimit: "MCP の直接接続で追加されるのはツールのみで、プラグインのスキルは含まれません。ツールの重複を避けるため、プラグインがオンの場合は先に /plugin disable computer-use を実行してください。",
  connectRuntime: "アプリには Node が含まれるため、別途インストールする必要はありません。別の場所にインストールした場合は、APP を実際のアプリバンドルのパスに設定してください。",
  connectReload: "実行中のターミナルセッションで /mcp reload を実行し、次のように依頼します：",
  connectPrompt: "request_access で Computer Use の権限を確認してください。入力操作は行わないでください。",
  connectExpected: "応答の via: app、ヘルパーのバージョン、不足している権限を確認してください。ヘルパーが見つからない場合は停止し、設定の案内に従ってください。これは接続と権限のみの確認です。",
  connectGuide: "MCP 設定ガイド",
  contributeTitle: "Computer Use の改善に参加",
  contributeBody: "ドキュメントの改善や、アプリの操作手順のテストと再現可能な結果の共有で協力できます。",
  contributeGuide: "貢献ガイド",
  contributeIssue: "問題を報告",
};
