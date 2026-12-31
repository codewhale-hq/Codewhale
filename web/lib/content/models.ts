import type { LocalizedText } from "./vocabulary";
import type { ModelFact, ProviderFact } from "../facts";

export const MODELS_COPY = {
  metaTitle: { en: "Models and providers · Codewhale", zh: "模型与提供商 · Codewhale" },
  metaDescription: { en: "Connect a hosted provider or a local server. Choose a model, check its limits and switch between turns.", zh: "连接托管提供商或本地服务器，选择模型、查看限制，并在回合之间切换。" },
  title: { en: "Models and providers", zh: "模型与提供商" },
  lead: { en: "Use a provider account, an API key or a local model. Wait for a reply to finish or stop it before switching providers or models.", zh: "可以使用提供商账号、API 密钥或本地模型。等回复结束或先停止当前回复，再切换提供商或模型。" },
  directoryTitle: { en: "Find a model", zh: "查找模型" },
  directoryLead: {
    en: "Choose a model to see the ID and limits each provider lists. Access depends on your account.",
    zh: "选择模型，查看各提供商列出的模型 ID 和限制。能否使用取决于你的账户。",
  },
  directoryChecked: { en: "Checked {time} UTC", zh: "上次检查时间为 {time} UTC" },
  directoryDelayed: { en: "Updates delayed · Last checked {time} UTC", zh: "更新延迟 · 上次检查时间为 {time} UTC" },
  directoryDownload: { en: "Model list (JSON)", zh: "模型列表（JSON）" },
  latestTitle: { en: "Recently added in {version}", zh: "{version} 版最近加入的模型" },
  latestLead: { en: "The latest addition to the catalog from each first-party provider. Dates are when Codewhale added the model, not the maker's release date.", zh: "每家一方提供商最近加入目录的模型。日期为 Codewhale 加入该模型的时间，不是厂商的发布日期。" },
  latestSince: { en: "In Codewhale since {date}", zh: "{date} 起已加入 Codewhale" },
  pickerTitle: { en: "Pick a model by name", zh: "按名称挑选模型" },
  pickerLead: {
    en: "Type /model to search in a session. In 0.10.6, you can also run codewhale models --search \"hy4.1 flash\" in a terminal to compare providers, prices and limits.",
    zh: "在会话中输入 /model 搜索。使用 0.10.6 时，还可以在终端运行 codewhale models --search \"hy4.1 flash\"，比较提供商、价格和限制。",
  },
  pickerTerminalLabel: {
    en: "Codewhale in a terminal. The model picker, searched for step-5, lists step-5 from StepFun as the current model, and below it step-5 from other providers.",
    zh: "终端中的 Codewhale。在模型选择器中搜索 step-5，把 StepFun 的 step-5 列为当前模型，其下是其他提供商提供的 step-5。",
  },
  pickerTerminalCaption: { en: "The model picker in version 0.10.5 of the terminal app.", zh: "终端应用 0.10.5 版中的模型选择器。" },
  pickerDesktopAlt: {
    en: "The Models settings in the desktop app, with the model for new sessions, the thinking level on Auto and one connected provider marked ready.",
    zh: "桌面应用的 Models 设置：新会话使用的模型、设为 Auto 的思考级别，以及一个标记为就绪的已连接提供商。",
  },
  pickerDesktopCaption: {
    en: "The desktop app reads the model list from each connected provider.",
    zh: "桌面应用会从每个已连接的提供商读取模型列表。",
  },
  setupTitle: { en: "Connect a model in three steps", zh: "三步连接模型" },
  setupLead: { en: "Version 0.10.6 includes a dated catalog for offline browsing. A listing alone does not confirm access.", zh: "0.10.6 内置带日期的模型目录，离线时也能浏览。列入目录不代表当前账号可用。" },
  steps: [
    {
      title: { en: "Choose a connection", zh: "选择连接方式" },
      detail: { en: "Start Codewhale and type `/connect`. For Ollama, start the local server and select it.", zh: "启动 Codewhale，输入 `/connect`。使用 Ollama 时，请先启动本地服务器，再选择它。" },
    },
    {
      title: { en: "Select a model", zh: "选择模型" },
      detail: { en: "Follow the provider’s sign-in or key instructions, then pick a model your account can use.", zh: "按照提供商的提示登录或输入密钥，再选择账号可用的模型。" },
    },
    {
      title: { en: "Switch or refresh", zh: "切换或刷新" },
      detail: { en: "Use `/provider` or `/model` to switch. In 0.10.6, `/model refresh` checks for new models without changing your choice.", zh: "用 `/provider` 或 `/model` 切换。在 0.10.6 中，`/model refresh` 会检查新模型，并保留当前选择。" },
    },
  ],
  routeCompatTitle: { en: "Any OpenAI-compatible endpoint", zh: "任何兼容 OpenAI 的端点" },
  routeCompatBody: { en: "Point Codewhale at any gateway or self-hosted server that speaks the OpenAI Chat Completions API, such as OrcaRouter or llama.cpp.", zh: "让 Codewhale 指向任何支持 OpenAI Chat Completions API 的网关或自托管服务，例如 OrcaRouter 或 llama.cpp。" },
  routeCompatConfig: { en: "Add a `[providers.<name>]` table to config.toml with `kind = \"openai-compatible\"` and its `base_url`, then select it with `provider = \"<name>\"`.", zh: "在 config.toml 中添加 `[providers.<name>]` 表，设置 `kind = \"openai-compatible\"` 与 `base_url`，再用 `provider = \"<name>\"` 选中它。" },
  providerDocs: { en: "Provider setup guides", zh: "提供商配置指南" },
  modelsTitle: { en: "Models in version {version}", zh: "{version} 版中的模型" },
  modelsLead: { en: "{count} models in the catalog of the published release, grouped by maker. A model reached through several providers is listed once.", zh: "已发布版本目录中的 {count} 个模型，按厂商分组。经多家提供商提供的同一模型只列一次。" },
  models: { en: "{count} models", zh: "{count} 个模型" },
  providerCount: { en: "Show all {count} provider routes", zh: "显示全部 {count} 条提供商路由" },
  colModel: { en: "Model", zh: "模型" },
  colContext: { en: "Context", zh: "上下文" },
  colAdded: { en: "In Codewhale since", zh: "加入 Codewhale 时间" },
  colKind: { en: "Type", zh: "类型" },
  reasoning: { en: "reasoning", zh: "推理" },
  listTitle: { en: "Providers and credential settings", zh: "提供商与凭据设置" },
  provider: { en: "Provider", zh: "提供商" },
  id: { en: "Provider ID", zh: "提供商 ID" },
  credential: { en: "Credential setting", zh: "凭据设置" },
  missing: { en: "Missing your provider?", zh: "没有找到你的提供商？" },
  request: { en: "Request support", zh: "申请支持" },
  otherMakers: { en: "Other makers", zh: "其他厂商" },
} satisfies Record<string, LocalizedText | { title: LocalizedText; detail: LocalizedText }[]>;

export const DIRECTORY_COPY = {
  search: { en: "Search models or IDs", zh: "搜索模型、ID 或提供商" },
  filter: { en: "Filter by provider", zh: "按提供商筛选" },
  all: { en: "All providers", zh: "全部提供商" },
  empty: { en: "No matches. Try another model or provider.", zh: "没有匹配的结果。请尝试其他模型或提供商。" },
  reset: { en: "Clear filters", zh: "清除筛选条件" },
  count: { en: "{shown} of {total} models", zh: "已显示 {shown} 个，共 {total} 个模型" },
  single: { en: "{total} model", zh: "{total} 个模型" },
  more: { en: "Show more models", zh: "显示更多模型" },
  context: MODELS_COPY.colContext,
  output: { en: "Max output", zh: "最大输出" },
  provider: MODELS_COPY.provider,
  id: { en: "Model ID", zh: "模型 ID" },
  released: { en: "Released", zh: "发布日期" },
  unknown: { en: "Unlisted", zh: "未列出" },
} satisfies Record<string, LocalizedText>;

export type DirectoryCopy = Record<keyof typeof DIRECTORY_COPY, string>;

export const FIRST_PARTY_PROVIDER_IDS = [
  "deepseek", "anthropic", "openai", "openai-codex", "google", "xai",
  "mistral", "moonshot", "zai", "minimax", "meta", "xiaomi-mimo", "stepfun",
];

export const MODEL_MAKERS: { key: string; label: string; providers: string[] }[] = [
  { key: "anthropic", label: "Anthropic", providers: ["Anthropic"] },
  { key: "openai", label: "OpenAI", providers: ["OpenAI", "OpenAI Codex"] },
  { key: "google", label: "Google", providers: ["Google"] },
  { key: "deepseek", label: "DeepSeek", providers: ["DeepSeek"] },
  { key: "xai", label: "xAI", providers: ["xAI"] },
  { key: "moonshot", label: "Moonshot/Kimi", providers: ["Moonshot/Kimi"] },
  { key: "qwen", label: "Qwen", providers: ["Qwen"] },
  { key: "zai", label: "Z.ai", providers: ["Z.ai"] },
  { key: "minimax", label: "MiniMax", providers: ["MiniMax"] },
  { key: "mistral", label: "Mistral", providers: ["Mistral"] },
  { key: "meta", label: "Meta", providers: ["Meta"] },
  { key: "xiaomi", label: "Xiaomi", providers: ["Xiaomi MiMo"] },
  { key: "stepfun", label: "StepFun", providers: ["StepFun"] },
];

const FIRST_PARTY_MAKERS = ["anthropic", "openai", "google", "deepseek", "xai"];
const PREVIEW_ID = /(?:^|[-/])(exp|preview)(?:-|$)/;
const SMALL_TIER_ID = /(?:^|[-/])(mini|nano|lite|flash|haiku|small|fast)(?:-|$)/;

const byNewest = (a: ModelFact, b: ModelFact) =>
  (b.addedAt ?? "").localeCompare(a.addedAt ?? "") ||
  b.id.localeCompare(a.id, "en", { numeric: true });

const byNewestFlagship = (a: ModelFact, b: ModelFact) =>
  (b.addedAt ?? "").localeCompare(a.addedAt ?? "") ||
  Number(SMALL_TIER_ID.test(a.id)) - Number(SMALL_TIER_ID.test(b.id)) ||
  b.id.localeCompare(a.id, "en", { numeric: true });

export function makerKeyOf(model: ModelFact): string {
  const maker = MODEL_MAKERS.find((m) => model.provider !== null && m.providers.includes(model.provider));
  return maker?.key ?? "other";
}

export function groupModelsByMaker(models: ModelFact[]) {
  const groups = [...MODEL_MAKERS.map((m) => ({ key: m.key, label: m.label })), { key: "other", label: "" }]
    .map((g) => ({ ...g, models: models.filter((m) => makerKeyOf(m) === g.key).sort(byNewest) }));
  return groups.filter((g) => g.models.length > 0);
}

export function latestFirstPartyModels(models: ModelFact[]) {
  return FIRST_PARTY_MAKERS
    .map((key) => ({
      key,
      label: MODEL_MAKERS.find((m) => m.key === key)?.label ?? key,
      model: models
        .filter((m) => makerKeyOf(m) === key && m.addedAt !== null && !PREVIEW_ID.test(m.id))
        .sort(byNewestFlagship)[0],
    }))
    .flatMap((entry) => (entry.model ? [{ ...entry, model: entry.model }] : []));
}

export function splitCode(text: string): { code: boolean; text: string }[] {
  return text.split("`").map((part, i) => ({ code: i % 2 === 1, text: part })).filter((p) => p.text);
}

export function sortProvidersFirstPartyFirst(providers: ProviderFact[]): ProviderFact[] {
  const rank = (p: ProviderFact) => {
    const i = FIRST_PARTY_PROVIDER_IDS.indexOf(p.id);
    return i === -1 ? FIRST_PARTY_PROVIDER_IDS.length : i;
  };
  return [...providers].sort((a, b) => rank(a) - rank(b) || a.label.localeCompare(b.label));
}

export function formatModelTokens(n: number | null): string {
  if (n === null) return "—";
  if (n >= 1_000_000) {
    const m = n / 1_000_000;
    return `${Number.isInteger(m) ? m : m.toFixed(2)}M`;
  }
  if (n >= 1_000) return `${Math.round(n / 1_000)}K`;
  return String(n);
}

export function formatModelDate(iso: string | null, dateLocale: string): string {
  if (!iso) return "—";
  const d = new Date(`${iso}T00:00:00Z`);
  if (!Number.isFinite(d.getTime())) return "—";
  return new Intl.DateTimeFormat(dateLocale, {
    dateStyle: "medium",
    timeZone: "UTC",
  }).format(d);
}
