# 自动工作流

> 英文原文：[AUTOMATIC_WORKFLOWS.md](../AUTOMATIC_WORKFLOWS.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-14。

小型或单步工作直接使用工具或 `agent`；需要协调多个智能体的 Swarm 会话使用 `/fleet`；当编排适合用代码表达时
（并行扇出、分阶段流水线、过滤、重试或候选搜索），使用 `workflow`。

相关文档：

- [编写工作流](WORKFLOW_AUTHORING.md) —— Python 工作流运行时与 `.workflow.py` 示例
- [配置](CONFIGURATION.md) —— `[workflow]` 设置项
- [沙箱](SANDBOX.md) —— 操作系统沙箱与虚拟机隔离

## 工作流如何运行

工作流在 Codewhale 内嵌的纯 Rust **Monty** 虚拟机（`codewhale-workflow-py`）中执行 Python 脚本。在所有平台上，脚本都**没有**
文件系统、shell、网络、环境变量或 FFI 访问权限；它们只能调用 `task()`、`parallel()`、`asyncio.gather()`、`pipeline()`、
`phase()`、`log()`/`print()` 和 `verify_candidate()`。所有实际的文件、shell 和网络操作都在派发的子智能体中进行，
并遵循常规的角色权限姿态、写入范围声明、工作树隔离和父级审批策略。

## 控制与配置

`config.toml` 中的 `[workflow]`：

| 设置项 | 默认值 | 含义 |
|------|---------|---------|
| `auto_start_read_only` | `true` | 只读运行可以不经审批卡片直接启动 |
| `require_approval_for_writes` | `true` | 需要更高权限的工作流启动时，须通过审批卡片 |
| `max_children` / `max_concurrent` / `max_depth` | `0` / `64` / `0` | 设为 0 时，子任务总数和深度不设上限；默认最多同时运行 64 个子任务（上限 128） |

`/workflow status [run_id]`、`/workflow cancel [run_id]`、`/workflow settings` 和 `/workflows` 直接根据运行日志
（`.codewhale/workflow-runs.jsonl`）查看和控制正在运行及已完成的工作流，不消耗模型回合。

## 示例场景

入库的 Python 工作流位于 `.codewhale/workflows/` 和 `docs/examples/dogfood-automatic/`：

1. `wf_a1_read_only_audit.workflow.py` —— 并行的只读侦察与综合
2. `wf_a2_staged_bugfix.workflow.py` —— 在工作树中实现，再由验证器检查
3. `wf_a3_partial_failure_synthesis.workflow.py` —— 部分失败时仍能完成的扇出
4. `wf_a4_cancel_mid_run.workflow.py` —— 运行中途取消
