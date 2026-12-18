# 原生运行时（Native Runtime）接入

> 英文原文：[NATIVE_RUNTIME.md](../NATIVE_RUNTIME.md)。
> 最后与英文同步日期（last synced with English revision）：2026-12-06。

这项边界明确的 `native_runtime_v1` 能力是对已认证本地 Control 的扩展。它不会启用已暂停的 App Server v2 迁移，也不会改变兼容模式 Control 的无工具权限边界。使用前必须已有正在运行的、已被捕获的 owner 进程。

使用以下命令行启动由 Desktop 选定的可执行文件：

```
codewhale app-server --stdio --attach-only --native-runtime
```

第一条 JSONL 帧为 JSON-RPC 2.0 请求 `runtime/attach`，必须带有请求 ID 以及封闭的参数集合：`contract_version:1`、`target_id`、正整数 `selection_revision`、规范化的绝对路径 `workspace`，以及 `expect_owner`（即现有的 `RuntimeOwnerReceipt`）。确认响应会回显所有绑定字段以及 `capabilities:["native_runtime_v1"]`。随后发送现有的 `initialize` 请求。辅助进程会校验其确认响应，并向 owner 发送 `initialized` 通知。完成初始化前不接受任何操作。遇到 EOF 会解除所有观察（observation）订阅。不存在启动回退机制，也不会自动重放变更（mutation）操作。

Desktop 可以在同一次调用中附加 `--describe-target`。此时通过标准输入仅发送一条 `runtime/describe-target` 请求，参数包括 `contract_version:1`、`workspace`、`expected_pid`、`expected_data_dir` 以及可选的 `config_path`。该进程会继承所选 supervisor 被捕获的环境变量；其中 `CODEWHALE_HOME` 和 `CODEWHALE_RUNTIME_DIR` 决定了 Engine 自身的端点解析器。`expected_data_dir` 必须是实际的规范化 Runtime 存储目录路径，而不是哈希值。该探测请求在不创建存储目录的前提下完成认证，并返回 `contract_version`、`workspace`、`expect_owner` 和 `capabilities`。此异步操作完成后，Desktop 必须重新校验当前选中的 supervisor 和目录。目标记录（target-record）路径或携带凭据的描述符均不属于该 API 的一部分。

封闭的请求 DTO 与方法名统一定义在 `crates/app-server-protocol/src/runtime.rs`（`NativeRuntimeRequest`）中。现有的 Runtime 返回结果保持不变；未知字段和未知方法会被拒绝。单条连接最多允许 64 个并发请求和 16 个观察订阅，单帧及输出字节上限均为 8 MiB。未完整的 JSONL 输入与已受理的请求体共享 8 MiB 的字节预算；现有的 WebSocket 传输层和 JSON 解码器另外各自具有有限的单帧缓冲区。这只是待处理输入上限，并非整个进程的堆内存上限。订阅确认响应会先于携带原始日志帧（journal frame）的 `runtime/event` 通知发出。`stream.end` 帧保留其可空序号（nullable sequence）。取消订阅（unsubscribe）仅解除附着关系。背压会终止某个观察订阅或关闭通道。其 `last_sent_sequence` 仅在写入器成功刷新（flush）后才更新，并不代表客户端已完成处理。重新连接需要重新获取新的选中回执，且不会重放之前的变更操作。

账号状态为只读。账号租约（lease）/导入/退出登录、配置写入、认领（claim）、关机、任意 HTTP/RPC 调用、动态工具注入、权限提升以及用户输入提交均未对外暴露。待处理的交互式输入仍可在 Runtime 线程详情中查看，并可在 Desktop 中作答。Chrome 原生消息分块（native Chrome message chunking）与目标记录文件校验归属 native-host 安装器/适配器负责；此 Engine 接口不会授权执行来自未校验目标记录的二进制路径。源码层面的跨平台支持本身并不等同于已安装环境下的 Windows ACL 或命名管道验收通过。
