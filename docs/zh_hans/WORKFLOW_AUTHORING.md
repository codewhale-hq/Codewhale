# 编写工作流

> 英文原文：[WORKFLOW_AUTHORING.md](../WORKFLOW_AUTHORING.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-14。

> **普通的单任务委派不需要工作流。** 范围明确的任务用 `agent`；需要协调多个智能体时用 `/fleet`（Swarm 模式）。
> 当编排本身就是代码时才使用 Workflow：并行扇出、分阶段流水线、重试、过滤、交叉检查或候选搜索。

Workflow 脚本是在 `codewhale-workflow-py` 中执行的 **Python** 程序，使用 Pydantic 的纯 Rust **Monty** 字节码虚拟机。
脚本只负责协调：在所有平台上，它都**没有**文件系统、shell、网络、环境变量或 C-FFI 访问权限。所有实际工作都由它派发的子智能体完成。

## 工具输入

| 输入 | 使用场景 |
|-------|-------------|
| `script` | 内联 Python 工作流源码 |
| `source_path` | 工作区内或 `~/.codewhale/workflows` 中已入库的 `.workflow.py` |

`script` 和 `source_path` 必须且只能提供一个。

## Python 运行时接口

| 原语 | 用途 |
|-----------|---------|
| `args` | 调用时传入的 JSON 参数（字典、列表、标量或 `None`） |
| `await task(...)` | 派发一个 Fleet/子智能体 worker（`prompt`、`label`、`role`、`profile`、`type`、`model`、`thinking`、`cwd`、`worktree`、`write_authority`、`write_roots`、`exact_files`、`response_schema`、`schema_repair_attempts`、`phase`） |
| `await parallel(items, mode="settled")` | 对可等待对象（`[task(...), ...]`）或无参数可调用对象并发扇出。模式：`"settled"`（默认，非致命失败变为 `None`）、`"fail-fast"`（取消其他任务并抛出异常）、`"partial"`（`{"__taskError": ...}`） |
| `await asyncio.gather(...)` | 对 `task(...)` 协程进行原生并发等待 |
| `await pipeline(items, stages, mode="settled")` | 让每个条目依次经过各阶段的异步流水线 |
| `phase(title)` | 在界面和运行日志中宣布一个具名的工作流阶段 |
| `log(...)` / `print(...)` | 向运行日志和界面输出进度 |
| `await verify_candidate(...)` | 由宿主管理的候选验证评估器（Linux bubblewrap） |

可以使用安全的纯 Rust 标准库模块（`json`、`re`、`asyncio`、`collections`、`itertools`、`functools`、`dataclasses`、
`math`、`statistics`、`csv`、`tomllib`、`hashlib`、`base64`）。任何操作系统调用（`os`、`pathlib` I/O、`time.sleep`、
`datetime.now`）都会以 `PermissionError` 失败，不会放行。

通过顶层 `return ...`、赋值 `result = ...`，或定义 `async def main(args): return ...`，返回一个可序列化为 JSON 的值。

## 示例

```python
async def main(args):
    phase("Audit")
    code_audit, test_audit = await parallel([
        task(label="code-audit", type="review", prompt="Audit crates/ for regressions. Read-only."),
        task(label="test-audit", type="verifier", prompt="Check missing tests. Read-only."),
    ])

    phase("Synthesize")
    summary = await task(
        label="summary",
        type="review",
        prompt=f"Combine findings:\n\nCode:\n{code_audit}\n\nTests:\n{test_audit}",
    )
    return {"summary": summary}
```

## 运行入库的工作流

`codewhale workflow run <name>` 会查找 `workflows/<name>.workflow.py`；在受信任的工作区中，还会查找
`.codewhale/workflows/<name>.workflow.py`（同时尝试 `-` 和 `_`）。保存在 `~/.codewhale/workflows/*.workflow.py` 和
`<workspace>/.codewhale/workflows/*.workflow.py` 的文件也会在 TUI 中显示为 `/<name>` 斜杠命令。

## 验证

- `cargo test -p codewhale-workflow-py --locked`
- 入库的示例：`.codewhale/workflows/*.workflow.py` 和 `docs/examples/dogfood-automatic/*.workflow.py`
