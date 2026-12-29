import type { CapabilityClaim, CapabilityContext } from "../capabilities";
import { showsReleasedText, sourcePlacement } from "../docs-release";
import toolFacts from "../../data/tool-schemas.generated.json";
import { compareVersions, FEATURE_CATALOGUE, type Feature } from "../features";
import type { LocalizedText } from "./vocabulary";

export interface ToolRow {
  name: string;
  detail: LocalizedText;
  until?: CapabilityClaim;
  capability?: CapabilityClaim;
}

export const EAGER_SET_CLAIM = { feature: "present-handoff" } as const;

const schemaRows = Object.entries(toolFacts.schemas).map(([name, fields]) => {
  const inputs = fields.join(" · ");
  return { name, detail: { en: inputs, zh: inputs } };
});

export const TOOLS_COPY = {
  metaTitle: { en: "Built-in tools · Codewhale Docs", zh: "内置工具 · Codewhale 文档" },
  metaDescription: { en: "Core tools, on-demand discovery, and tool names in saved transcripts.", zh: "核心工具、按需发现，以及已保存会话记录中的工具名称。" },
  title: { en: "Built-in tools", zh: "内置工具" },
  lead: { en: "Codewhale starts with tools for common tasks and loads specialized tools on demand. Mode and approval settings apply to both.", zh: "Codewhale 启动时提供常用工具，并按需加载专用工具。两者均受模式和审批设置约束。" },
  inputGuide: { en: "A question mark marks an optional input. Some actions require additional fields.", zh: "问号表示可选参数。部分操作需要额外的参数。" },
  leadSource: { en: "A default Work session starts with twelve native tools for reading, editing, running commands, and delegating, plus one discovery tool: execute_tools in code mode, or tool_search where code mode is off or not offered.", zh: "默认工作模式下，会话一开始就带着十二个原生工具，用于阅读、修改、运行命令和委派任务，外加一个发现工具：代码模式下是 execute_tools，代码模式关闭或不提供时是 tool_search。" },
  reference: { en: "Tool contract and design rationale", zh: "工具约定与设计说明" },
  rows: [
    { name: "read", detail: { en: "path · offset? · limit? · pages?", zh: "path · offset? · limit? · pages?" } },
    { name: "write", detail: { en: "path · content", zh: "path · content" } },
    { name: "edit", detail: { en: "path · edits", zh: "path · edits" } },
    { name: "list_dir", detail: { en: "List a workspace directory.", zh: "列出工作区目录。" } },
    { name: "file_search", detail: { en: "Find workspace files by name, path, or glob pattern.", zh: "按文件名、路径或 glob 通配模式查找工作区文件。" } },
    { name: "bash", detail: { en: "Run a command. Set background to true for a task ID, then use task_shell_wait to wait or cancel.", zh: "运行命令。将 background 设为 true 即可获得任务 ID，再用 task_shell_wait 等待或取消任务。" } },
    { name: "agent", detail: { en: "Delegate work to child agents.", zh: "把工作委派给子 Agent。" } },
    { name: "todo_write", detail: { en: "Replace the task list with content and status entries.", zh: "用包含内容与状态的条目替换任务列表。" } },
    { name: "create_goal · get_goal · update_goal", detail: { en: "Create, inspect and update the active goal.", zh: "创建、查看与更新当前目标。" } },
    { name: "task_shell_wait", detail: { en: "Poll or stop a background shell task by task_id.", zh: "按 task_id 轮询或停止后台 shell 任务。" } },
    { name: "retrieve_tool_result", detail: { en: "Inspect retained tool evidence by reference with bounds.", zh: "按引用在限定范围内检查保留的工具证据。" } },
    { name: "load_skill", detail: { en: "Load a skill by exact name, or pass query to search the catalogue.", zh: "按确切名称加载技能，或传入 query 搜索技能目录。" } },
    { name: "tool_search", detail: { en: "Discover policy-allowed tools. Each child has its own search and activation cache.", zh: "发现策略允许的工具。每个子 Agent 拥有独立的搜索与激活缓存。" } },
    { name: "workflow", detail: { en: "Plan, run and inspect multi-agent phases with dependencies and completion checks.", zh: "规划、运行并查看带依赖与完成检查的多智能体阶段。" }, until: EAGER_SET_CLAIM },
    { name: "Git · Run · tasks · remember · Web · MCP · plugins", detail: { en: "Deferred: loaded by tool_search only when policy permits.", zh: "延迟加载：仅在策略允许时由 tool_search 加载。" }, until: EAGER_SET_CLAIM },
    { name: "grep_files", detail: { en: "Find matching content in workspace files.", zh: "查找工作区文件中匹配的内容。" }, capability: EAGER_SET_CLAIM },
    { name: "present", detail: { en: "Hand off 1–32 existing files with SHA-256 receipts; read-only.", zh: "以 SHA-256 回执交付 1–32 个现有文件；只读。" }, capability: EAGER_SET_CLAIM },
    { name: "workflow · context_archive_search · Git · Run · tasks · remember · Web · MCP · plugins", detail: { en: "Deferred: discovered inside execute_tools (or loaded by tool_search where offered) only when policy permits. context_archive_search searches and reads compacted history, with credentials masked.", zh: "延迟加载：仅在策略允许时可在 execute_tools 内发现（或在提供 tool_search 的表面上由其加载）。context_archive_search 用于搜索并读取被压缩替换的历史内容，凭据会被遮蔽。" }, capability: EAGER_SET_CLAIM },
    { name: "16 names / 32 KiB", detail: { en: "Conversation toolbox cache; independent per child and revalidated every turn.", zh: "会话工具箱缓存；每个子 Agent 独立，每轮重新校验。" } },
    { name: "Web search/fetch", detail: { en: "Scout and Reviewer children can discover these without gaining mutation or arbitrary network authority.", zh: "侦察与审查子 Agent 可发现这些工具，但不会因此获得写入或任意网络权限。" } },
    { name: "MCP", detail: { en: "mcp_<server>_<tool> — registered from ~/.codewhale/mcp.json.", zh: "mcp_<server>_<tool>——从 ~/.codewhale/mcp.json 注册。" } },
  ],
  compatibilityTitle: { en: "Saved transcripts and protocol clients", zh: "已保存的会话记录与协议客户端" },
  lspTitle: { en: "Read language-server diagnostics", zh: "读取语言服务器诊断" },
  lspBody: { en: "After file edits, LSP diagnostics can report errors to the agent. Add a custom server by file extension under [lsp.custom]; install the server executable separately.", zh: "文件修改后，LSP 诊断可向智能体报告错误。通过 [lsp.custom] 按扩展名添加自定义服务器；服务器可执行文件需要单独安装。" },
  lspDocs: { en: "PHP and custom LSP server setup", zh: "PHP 与自定义 LSP 服务器设置" },
  compatibility: { en: "Protocol clients can call read_file, write_file and edit_file by name. Model catalogs use read, write and edit. Saved transcripts keep their original tool names.", zh: "协议客户端可以按名称调用 read_file、write_file 和 edit_file。模型工具目录使用 read、write 和 edit。已保存的会话记录会保留原有的工具名称。" },
} satisfies {
  metaTitle: LocalizedText;
  metaDescription: LocalizedText;
  title: LocalizedText;
  lead: LocalizedText;
  inputGuide: LocalizedText;
  reference: LocalizedText;
  leadSource: LocalizedText;
  rows: ToolRow[];
  compatibilityTitle: LocalizedText;
  lspTitle: LocalizedText;
  lspBody: LocalizedText;
  lspDocs: LocalizedText;
  compatibility: LocalizedText;
};

export function toolRowsFor(context: CapabilityContext, features: readonly Feature[] = FEATURE_CATALOGUE.features): { body: ToolRow[]; source: ToolRow[]; released: boolean } {
  const placement = (row: ToolRow) => (row.capability ? sourcePlacement(row.capability, context, features) : "body");
  const version = context.release && compareVersions(toolFacts.version, context.release.version);
  const body = TOOLS_COPY.rows.filter((row) => (row.capability ? placement(row) === "body" : showsReleasedText(row.until, context, features)));
  const source = TOOLS_COPY.rows.filter((row) => row.capability && placement(row) === "source");
  return {
    body: version !== null && version <= 0 ? body.map((row) => schemaRows.find(({ name }) => row.name === name) ?? row) : body,
    source: version !== null && version > 0 ? [...schemaRows, ...source] : source,
    released: showsReleasedText(EAGER_SET_CLAIM, context, features),
  };
}
