# 用户记忆

> 英文原文：[MEMORY.md](../MEMORY.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-23。

用户记忆给模型提供一小块本地持久存储，用来存放应当跨会话保留的偏好和约定——
“我更喜欢 pytest 而不是 unittest”、“这个代码库用 4 空格缩进”——这样就不用每次
对话都重复一遍。

**原生记忆存储**是唯一的记忆系统。它是一个本地 SQLite 数据库，
完全离线，作用范围按仓库 git origin 的哈希划分。
旧的单文件（`~/.deepseek/memory.md`）推送/注入路径，以及计划中的 Moraine MCP
后端，都已移除。仓库里从未发布过 Moraine 服务器，而原生存储已经提供了同样的架构：
持久的本地数据库，加上可重建的搜索索引。

记忆需要**主动启用**。默认禁用状态下，不会加载任何内容，不会拦截任何输入，
`remember` 工具也不会出现在模型面前。

## 启用记忆

方式一，设置环境变量：

```bash
export DEEPSEEK_MEMORY=on
```

可接受的“真值”有 `1`、`on`、`true`、`yes`、`y` 和 `enabled`。

或者，在 `~/.codewhale/config.toml` 里添加：

```toml
[memory]
enabled = true
```

切换后需要重启 TUI。关闭记忆就是反过来做同样的设置。

## 目录结构

存储放在旧版 `memory_path` 锚点旁边，是一个 `memory/` 目录。默认的
`memory_path = "~/.codewhale/memory.md"` 会重新落到 `~/.codewhale/memory/`：

```text
~/.codewhale/memory/
└── store.sqlite3           # authoritative structured database
```

数据库是权威数据源（`crates/runtime/src/native_memory.rs` 中的
`NativeMemoryStore::index_path`）。不要把它当文本编辑，也不要当缓存删除；
`/memory reindex` 只重建它派生的搜索索引。`global/MEMORY.md` 和
`workspace/<id>/MEMORY.md` 只作为条目作用域的来源标签出现，Codewhale 不会
写这些文件。配置的 `memory_path` **只是一个锚点**：文件名会被丢掉，存储放在
它旁边的 `memory/` 目录里。随包提供的示例保留 `~/.codewhale/memory.md`，
所以存储最终落在 `~/.codewhale/memory/store.sqlite3`。

## 注入什么内容

启用记忆后，系统提示词里会带上一段记忆条目：有大小上限，带来源标记，
最多 32 条 / 12,000 字符，涵盖全局作用域和当前工作区作用域。这段内容外面包了一层标记，
标明它是**不可信的用户数据**，而不是第二层指令。注入部分之外还需要更多内容时，
模型可以对 FTS5 索引调用 `memory_search` 工具（`query` 用于搜索，`id` 用于读取单条记忆）。

初始记忆快照属于会话开始时冻结的提示词前缀。会话过程中发现的变更会作为历史追加，
具体见 [CACHE.md](./CACHE.md)；原生笔记更新和外部召回，都不得在每一回合
重写系统提示词或工具目录。

子智能体继承同一份记忆包：子级的系统提示词会带上父会话的这段内容，再加上
`## Memory Hygiene` 指引，因此钉住的规则能传到真正改文件的智能体手里。
子级根据继承来的 `memory_path` 重新组装这份内容，没有单独的开关，也不会出现空信封，
同时不记录自己的上下文回执。参见
[SUBAGENTS.md](./SUBAGENTS.md#记忆与-remember-工具489)。

## 三种添加记忆的方式

### 1. 输入框里的 `# ` 前缀（#492）

在输入框里输入以 `#` 开头（但不是 `##` 或 `#!`）的单行内容：

```
# remember to use 4-space indentation in this repo
```

TUI 会拦截这行输入，并通过模型工具所用的同一条 `NativeMemoryStore::remember`
路径，把笔记保存为一条**全局**候选；在 Context Lens 中审核之前，它一直是候选。
**不会触发回合**——这行输入会被直接收走，状态行会确认已记录（显示的是全局作用域的
`global/MEMORY.md` 来源标签，不是磁盘上的文件），你可以接着输入真正想问的问题。

多个 `#` 组成的前缀会刻意当成普通回合提交，这样粘贴 Markdown 标题时
不会有意外。

### 2. `/memory` 斜杠命令

用来查看和维护原生存储。`/memory native …` 是同一组子命令的兼容别名
（`crates/tui/src/commands/groups/memory/memory.rs`）。

| 子命令 | 效果 |
|-----------------|-----------------------------------------------------------|
| `/memory`、`/memory show`、`/memory status` | 存储根目录和权威数据库路径 |
| `/memory path` | 存储根目录 |
| `/memory search <query>` | 在当前作用域搜索已审核的现行条目 |
| `/memory get <numeric-id>` | 读取一条条目 |
| `/memory remember [global\|workspace] <note>` | 把一条笔记保存到该作用域（默认 `global`） |
| `/memory import` | 把旧的单文件导入为候选；原文件保留 |
| `/memory export` | 以非权威的 Markdown 导出条目 |
| `/memory reindex` | 重建派生的搜索索引 |
| `/memory clear <global\|workspace\|all> --confirm` | 删除该作用域的条目（`delete` 是别名） |
| `/memory edit` | 指向 Context Lens；数据库不按 Markdown 编辑 |
| `/memory help` | 显示该命令的帮助 |

其他任何输入都会打印帮助。没有 `/memory add`；请用 `/memory remember`。

### 3. `remember` 工具（自动捕获，#489）

启用记忆后，模型会得到一个 `remember` 工具：

```json
{
  "name": "remember",
  "input_schema": {
    "type": "object",
    "additionalProperties": false,
    "properties": {
      "action":   { "type": "string", "enum": ["append", "revise", "list"], "default": "append" },
      "note":     { "type": "string", "minLength": 1, "maxLength": 8192 },
      "scope":    { "type": "string", "enum": ["global", "workspace"] },
      "replaces": { "type": "string" },
      "evidence": { "type": "string" },
      "limit":    { "type": "integer", "minimum": 1, "maximum": 20, "default": 8 }
    }
  }
}
```

模型一旦发现值得跨会话保留的东西——偏好、约定或事实——就会用它记下来。
`append`（默认）提议一条新笔记；`revise` 提议一条更正，需要在 `replaces` 里给出
当前笔记的原文，并给出 `evidence`；`list` 返回最多 `limit` 条现行笔记。
每次捕获都是一条待在 Context Lens 中审核的候选，不是生效的上下文，这个工具也从不
替换或删除已有记忆。这个工具自身免审批：它只能提议候选，批准、更正和遗忘都由
Context Lens 负责。`append` 和 `revise` 的作用域默认是 `workspace`。

## 什么不该写进记忆

记忆只存放**持久**的信号。下面这些不应该放进去：

- **机密信息**——不要放 API 密钥、令牌、密码。数据库没有静态加密，
  条目还会被注入系统提示词。
- **临时任务状态**——“我现在正在改解析器”每次会话都会变，不属于跨会话记忆。
- **对话片段**——引文式的笔记应该用 `/note` 写进 `.codewhale/notes.md`，不是记忆。
- **长篇指令**——超过几句话的内容应该放在 `AGENTS.md`（项目级）或技能（skill）里。

## 隐私与作用域

原生存储保存在你自己的机器上，不会自动同步到云端记忆服务。启用记忆后，
召回的记忆条目会作为提示词上下文发送给所选的提供商。不要把机密写进去。
工作区作用域的记忆以仓库 git origin 的哈希为键，因此一个仓库的笔记永远不会
泄漏到另一个仓库的提示词里。

## 外部记忆服务

持久记忆靠原生存储就已经能用了。一等后端选择目前只接受 `native` 和 `off`；
没有受支持的 `external`、`mem0` 或 `memcode` 后端设置。

第三方记忆服务可以通过现有的 [MCP](./MCP.md) 或[插件](./PLUGINS.md)集成来提供
工具。那些工具是服务自己的，不会替代 `remember`、`memory_search`、
`/memory native`，也不会替代 `#` 快捷添加路径。启用之前，先看看插件要哪些权限，
以及服务会把数据送到哪里。外部服务不可用时必须如实报告失败，而不是悄悄把笔记发到别的
后端。

未来的一等后端，必须在每个记忆入口覆盖捕获、搜索、纠正、删除，
以及作用域和错误报告。它还必须在上面的缓存契约下，把易变的召回内容放进只追加的历史里。
这次完整迁移记录在 [#6050](https://github.com/codewhale-hq/Codewhale/issues/6050) 里。
Codewhale 没有声称完成这次迁移，也没有声称提供商业记忆集成。

## 配置参考

```toml
# ~/.codewhale/config.toml
[memory]
enabled = true                    # default false; or set DEEPSEEK_MEMORY=on
# Optional explicit backend selection:
# backend = "native"              # "native" or "off" (default: off)
```

| 设置项 | 默认值 | 覆盖方式 |
|-----------------------|-------------------------------|---------------------------------------|
| 记忆开关 | `false` | `[memory] enabled = true` 或 `DEEPSEEK_MEMORY=on` |
| 后端 | `off` | `[memory] backend = "native"` |
| 存储根目录 | `~/.codewhale/memory/` | 由 `memory_path` 推导 |

## 重用一个检查点名称

会话检查点过期后，`resume` 无法再恢复它。要用同一个名称保存新的检查点，请省略预期版本号。
新版本会接续之前的序号。如果保存时仍提供已过期的回执，将返回 `RevisionConflict`。

如果另一个写入者先保存了，请先读取当前检查点，再决定是否替换它。
活动中的检查点仍然需要它当前的版本号。

## 相关文档

- `docs/SUBAGENTS.md`——子智能体（sub-agent）会继承记忆，也可以使用 `remember` 工具。
- `docs/CONFIGURATION.md`——完整的配置参考。
- Issue [#489](https://github.com/codewhale-hq/Codewhale/issues/489)
  ——跟踪这项工作的第一阶段 EPIC。
